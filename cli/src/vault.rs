use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use crate::tr;
use std::path::PathBuf;

// Khoá vault là 256-bit ngẫu nhiên từ server nên không cần PBKDF2 nặng; vault cũ vẫn đọc theo iter trong envelope
pub const ITER: u32 = 1_000;
pub fn need_master() -> &'static str {
    tr("vault cũ khoá bằng master password, nhập một lần để chuyển sang khoá tài khoản", "old vault is locked with a master password, enter it once to switch to the account key")
}
pub const DEFAULT_MODEL: &str = "anthropic/claude-sonnet-5.5";

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Vault {
    pub hosts: Vec<Host>,
    pub keys: Vec<Key>,
    pub openrouter_key: String,
    pub model: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub key: String,
    #[serde(default = "yes")]
    pub tmux: bool,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    pub name: String,
    pub private_key: String,
    pub public_key: String,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    v: u32,
    salt: String,
    iter: u32,
    data: String,
}

fn derive(pass: &str, salt: &[u8], iter: u32) -> [u8; 32] {
    let mut k = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pass.as_bytes(), salt, iter, &mut k);
    k
}

pub fn seal(v: &Vault, pass: &str) -> Result<String> {
    let salt: [u8; 16] = rand::random();
    let nonce: [u8; 12] = rand::random();
    let cipher = Aes256Gcm::new_from_slice(&derive(pass, &salt, ITER))?;
    let ct = cipher
        .encrypt(&Nonce::try_from(&nonce[..])?, serde_json::to_vec(v)?.as_slice())
        .map_err(|_| anyhow!(tr("mã hoá lỗi", "encryption failed")))?;
    let data = [&nonce[..], &ct].concat();
    Ok(serde_json::to_string(&Envelope { v: 1, salt: B64.encode(salt), iter: ITER, data: B64.encode(data) })?)
}

pub fn open(text: &str, pass: &str) -> Result<Vault> {
    let e: Envelope = serde_json::from_str(text).context(tr("vault hỏng", "vault is corrupted"))?;
    let data = B64.decode(e.data)?;
    if data.len() < 28 {
        bail!(tr("vault hỏng", "vault is corrupted"));
    }
    let cipher = Aes256Gcm::new_from_slice(&derive(pass, &B64.decode(e.salt)?, e.iter))?;
    let pt = cipher
        .decrypt(&Nonce::try_from(&data[..12])?, &data[12..])
        .map_err(|_| anyhow!(tr("sai khoá vault", "wrong vault key")))?;
    Ok(serde_json::from_slice(&pt)?)
}

pub fn dir() -> PathBuf {
    let d = std::env::home_dir().expect("no home").join(".kick");
    std::fs::create_dir_all(&d).ok();
    d
}

fn secret(name: &str) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new("kick-terminal", name)?)
}

pub fn get_secret(name: &str) -> Option<String> {
    secret(name).ok()?.get_password().ok()
}

pub fn set_secret(name: &str, val: &str) -> Result<()> {
    Ok(secret(name)?.set_password(val)?)
}

pub fn del_secret(name: &str) {
    if let Ok(e) = secret(name) {
        e.delete_credential().ok();
    }
}

pub fn email() -> Option<String> {
    std::fs::read_to_string(dir().join("email")).ok().filter(|s| !s.is_empty())
}

pub fn logout() {
    del_secret("session");
    del_secret("master");
    del_secret("vkey");
    std::fs::remove_file(dir().join("email")).ok();
    std::fs::remove_file(dir().join("vault.kick")).ok();
}

pub fn ask(v: &Vault, q: &str) -> Result<String> {
    chat(v, &[("system".into(), "You are a Linux/VPS terminal assistant. Reply in the language of the question, very short. Put runnable commands in a ```bash``` block.".into()), ("user".into(), q.into())])
}

/// Hội thoại OpenRouter: [(role, content)]
pub fn chat(v: &Vault, msgs: &[(String, String)]) -> Result<String> {
    if v.openrouter_key.is_empty() {
        bail!(tr("chưa có OpenRouter key", "no OpenRouter key"));
    }
    let messages: Vec<_> = msgs.iter().map(|(r, c)| serde_json::json!({"role": r, "content": c})).collect();
    let body = serde_json::json!({"model": if v.model.is_empty() { DEFAULT_MODEL } else { &v.model }, "messages": messages});
    let r: serde_json::Value = ureq::post("https://openrouter.ai/api/v1/chat/completions")
        .header("Authorization", &format!("Bearer {}", v.openrouter_key))
        .send_json(body)?
        .body_mut()
        .read_json()?;
    r["choices"][0]["message"]["content"].as_str().map(String::from).ok_or_else(|| anyhow!("{}: {r}", tr("AI lỗi", "AI error")))
}

pub fn api() -> String {
    std::env::var("KICK_API").unwrap_or_else(|_| "https://terminal.kick.vn".into()).trim_end_matches('/').to_string()
}

// Khoá vault server cấp theo tài khoản Google, cache trong keyring
fn key() -> Result<String> {
    if let Some(k) = get_secret("vkey") {
        return Ok(k);
    }
    let (code, text) = call("GET", "/vault/key", None)?;
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let k = v["key"].as_str().filter(|_| code == 200).ok_or_else(|| anyhow!("{} ({code})", tr("server không cấp khoá vault", "server did not issue a vault key")))?;
    set_secret("vkey", k)?;
    Ok(k.into())
}

// Vault cũ khoá bằng master password: mở bằng master rồi lưu lại bằng khoá tài khoản
fn open_any(text: &str, key: &str) -> Result<Vault> {
    if let Ok(v) = open(text, key) {
        return Ok(v);
    }
    let m = get_secret("master").ok_or_else(|| anyhow!(need_master()))?;
    let v = open(text, &m).map_err(|_| {
        del_secret("master");
        anyhow!(tr("sai master password", "wrong master password"))
    })?;
    if save(&v).is_ok() {
        del_secret("master");
    }
    Ok(v)
}


fn msg(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body).ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or_else(|| body.chars().take(200).collect())
}

// Gọi backend /api/v1 kèm token đăng nhập Google
pub fn call(method: &str, path: &str, body: Option<&str>) -> Result<(u16, String)> {
    let token = get_secret("session").ok_or_else(|| anyhow!(tr("chưa đăng nhập, chạy: kick login", "not signed in, run: kick login")))?;
    let url = format!("{}/api/v1{path}", api());
    let auth = format!("Bearer {token}");
    let lang = if crate::is_en() { "en" } else { "vi" };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .into();
    let mut res = match method {
        "GET" => agent.get(&url).header("Authorization", &auth).header("Accept-Language", lang).call()?,
        "DELETE" => agent.delete(&url).header("Authorization", &auth).header("Accept-Language", lang).call()?,
        m => {
            let r = if m == "PUT" { agent.put(&url) } else { agent.post(&url) };
            r.header("Authorization", &auth).header("Accept-Language", lang).header("Content-Type", "application/json").send(body.unwrap_or(""))?
        }
    };
    let code = res.status().as_u16();
    let text = res.body_mut().read_to_string()?;
    match code {
        401 => bail!(tr("phiên đăng nhập hết hạn hoặc bị thu hồi, chạy: kick login", "session expired or revoked, run: kick login")),
        200 | 404 => Ok((code, text)),
        c => bail!("{} {c}: {}", tr("server lỗi", "server error"), msg(&text)),
    }
}

fn pull() -> Result<Option<String>> {
    let (code, text) = call("GET", "/vault", None)?;
    Ok((code == 200).then_some(text))
}

fn push(body: &str) -> Result<()> {
    call("PUT", "/vault", Some(body)).map(|_| ())
}

// Mở trình duyệt đăng nhập Google, nhận token qua 127.0.0.1
pub fn login() -> Result<String> {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    let lang = if crate::is_en() { "%3Flang%3Den" } else { "" };
    let url = format!("{}/api/v1/auth/google?redirect=http://127.0.0.1:{}/cb{lang}", api(), l.local_addr()?.port());
    println!("{}\n{url}", tr("Đăng nhập Google trong trình duyệt (không tự mở thì bấm link):", "Sign in with Google in the browser (open the link if it does not open):"));
    open_browser(&url);
    loop {
        let (mut s, _) = l.accept()?;
        let mut buf = [0u8; 8192];
        let n = s.read(&mut buf)?;
        let req = String::from_utf8_lossy(&buf[..n]);
        let path = req.split_whitespace().nth(1).unwrap_or("");
        if !path.starts_with("/cb") {
            s.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n").ok();
            continue;
        }
        let q: std::collections::HashMap<String, String> = path
            .split_once('?')
            .map_or("", |x| x.1)
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.to_string(), pct(v)))
            .collect();
        let done = |s: &mut std::net::TcpStream, text: &str| {
            let text = text.replace('&', "&amp;").replace('<', "&lt;");
            let page = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<body style=\"background:#131313;color:#fefefe;font-family:system-ui;display:grid;place-items:center;height:100vh;margin:0\"><h2>{text}</h2></body>");
            s.write_all(page.as_bytes()).ok();
        };
        if let Some(e) = q.get("error") {
            done(&mut s, e);
            bail!("{e}");
        }
        let (Some(token), Some(email)) = (q.get("token"), q.get("email")) else {
            done(&mut s, tr("Thiếu token", "Missing token"));
            bail!(tr("server không trả token", "server returned no token"));
        };
        done(&mut s, tr("Đăng nhập xong, quay lại terminal", "Signed in, go back to the terminal"));
        set_secret("session", token)?;
        del_secret("vkey");
        std::fs::write(dir().join("email"), email)?;
        std::fs::remove_file(dir().join("vault.kick")).ok();
        return Ok(email.clone());
    }
}

fn pct(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("x"), 16) {
                Ok(v) => {
                    out.push(v);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn open_browser(url: &str) {
    #[cfg(windows)]
    let cmd = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let cmd = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = std::process::Command::new("xdg-open").arg(url).spawn();
    cmd.ok();
}

pub fn load() -> Result<Vault> {
    load_mode(false)
}

// sửa vault thì bắt buộc kéo được bản mới, tránh ghi đè R2 bằng bản cũ
pub fn load_fresh() -> Result<Vault> {
    load_mode(true)
}

fn load_mode(strict: bool) -> Result<Vault> {
    let pass = key()?;
    let cache = dir().join("vault.kick");
    let text = match pull() {
        Ok(Some(t)) => {
            std::fs::write(&cache, &t)?;
            Some(t)
        }
        Ok(None) => None,
        Err(e) if strict => return Err(e.context(tr("không kéo được vault từ server", "could not fetch the vault from the server"))),
        Err(e) => {
            eprintln!("[kick] offline ({e}), {}", tr("dùng bản lưu máy", "using the local copy"));
            std::fs::read_to_string(&cache).ok()
        }
    };
    match text {
        Some(t) => open_any(&t, &pass),
        None => Ok(Vault::default()),
    }
}

// ponytail: pull → sửa → push, ai ghi sau thắng; cần merge thì thêm If-Match ETag
pub fn save(v: &Vault) -> Result<()> {
    let text = seal(v, &key()?)?;
    std::fs::write(dir().join("vault.kick"), &text)?;
    push(&text)
}

pub fn keygen(name: &str) -> Result<Key> {
    let seed: [u8; 32] = rand::random();
    let mut k = russh::keys::PrivateKey::from(russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&seed));
    k.set_comment(format!("kick-{name}"));
    Ok(Key {
        name: name.into(),
        private_key: k.to_openssh(russh::keys::ssh_key::LineEnding::LF)?.to_string(),
        public_key: k.public_key().to_openssh()?,
    })
}

pub fn import_key(name: &str, public: &str, pem: &str) -> Result<Key> {
    if pem.trim().is_empty() { bail!(tr("Thiếu khoá riêng", "Private key is missing")) }
    let k = russh::keys::decode_secret_key(pem.trim(), None).context(tr("Khoá riêng lỗi hoặc có passphrase", "Invalid private key or it has a passphrase"))?;
    let mut line = k.public_key().to_openssh()?;
    if !public.trim().is_empty() {
        let p = russh::keys::PublicKey::from_openssh(public.trim()).context(tr("Khoá công khai lỗi", "Invalid public key"))?;
        if p.key_data() != k.public_key().key_data() { bail!(tr("Khoá công khai không khớp khoá riêng", "Public key does not match the private key")) }
        line = public.trim().into();
    }
    // dòng này được ghép vào lệnh shell
    line.retain(|c| c != '\'' && !c.is_control());
    Ok(Key { name: name.into(), private_key: pem.trim().to_string() + "\n", public_key: line })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut v = Vault::default();
        v.keys.push(keygen("t").unwrap());
        let s = seal(&v, "pw").unwrap();
        assert!(open(&s, "bad").is_err());
        let back = open(&s, "pw").unwrap();
        assert_eq!(back.keys[0].public_key, v.keys[0].public_key);
        assert!(back.keys[0].public_key.starts_with("ssh-ed25519 "));
        let k = &back.keys[0];
        assert_eq!(import_key("x", "", &k.private_key).unwrap().public_key, k.public_key);
        let own = format!("{} me'; rm x", k.public_key.rsplit_once(' ').unwrap().0);
        assert_eq!(import_key("x", &own, &k.private_key).unwrap().public_key, own.replace('\'', ""));
        assert!(import_key("x", &keygen("y").unwrap().public_key, &k.private_key).is_err());
        assert!(import_key("x", &k.public_key, "").is_err());
        assert_eq!(pct("a%40kick.vn+x%C3%A1"), "a@kick.vn xá");
        assert_eq!(pct("100%"), "100%");
    }
}
