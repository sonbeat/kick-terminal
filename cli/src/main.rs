use kick::{is_en, ssh, tr, vault};

use anyhow::{Result, anyhow, bail};
use dialoguer::{Confirm, FuzzySelect, Input, Password, Select};
use vault::{DEFAULT_MODEL, Host, Vault};

const HELP: &str = "kick                     menu (double-click kick.exe cũng vậy)
kick <tên>               vào VPS (tự vào tmux, tự nối lại)
kick ls                  danh sách VPS + key
kick add                 thêm VPS
kick rm <tên>            xoá VPS
kick keygen <tên>        tạo SSH key ed25519 (lưu vault, sync cloud)
kick import <tên> <file> nhập key có sẵn (vd ~/.ssh/id_ed25519)
kick push-key <key> <vps> cài key lên VPS rồi chuyển VPS sang dùng key
kick pub <key>           in public key
kick ai <câu hỏi>        hỏi AI (OpenRouter)
kick ai-key              nhập OpenRouter key + model (lưu vault)
kick local               chỉ lưu trên máy này, không cần tài khoản
kick login [server]      đồng bộ nhiều máy qua server riêng (đăng nhập Google)
kick accounts [rm <email>]  (admin) xem / xoá vault các account";

const HELP_EN: &str = "kick                     menu (same as double-clicking kick.exe)
kick <name>              open a VPS (tmux, auto reconnect)
kick ls                  list VPS + keys
kick add                 add a VPS
kick rm <name>           remove a VPS
kick keygen <name>       generate an ed25519 SSH key (vault, cloud sync)
kick import <name> <file> import an existing key (e.g. ~/.ssh/id_ed25519)
kick push-key <key> <vps> install a key on a VPS, then switch it to the key
kick pub <key>           print a public key
kick ai <question>       ask AI (OpenRouter)
kick ai-key              set OpenRouter key + model (vault)
kick local               keep the vault on this device only, no account
kick login [server]      sync devices through your own server (Google sign-in)
kick accounts [rm <email>]  (admin) list / delete account vaults";

#[tokio::main]
async fn main() {
    kick::set_lang(std::fs::read_to_string(vault::dir().join("look")).ok().and_then(|s| s.split_whitespace().nth(2)?.parse().ok()).unwrap_or(0));
    if let Err(e) = run().await {
        eprintln!("\x1b[31m{}: {e:#}\x1b[0m", tr("lỗi", "error"));
        if own_console() {
            eprintln!("{}", tr("Nhấn Enter để đóng", "Press Enter to close"));
            std::io::stdin().read_line(&mut String::new()).ok();
        }
        std::process::exit(1);
    }
}

// Mở bằng double-click (cửa sổ console riêng) thì giữ cửa sổ khi lỗi
fn own_console() -> bool {
    #[cfg(windows)]
    unsafe {
        let mut ids = [0u32; 4];
        windows_sys::Win32::System::Console::GetConsoleProcessList(ids.as_mut_ptr(), 4) == 1
    }
    #[cfg(not(windows))]
    false
}

async fn menu() -> Result<()> {
    if !vault::ready() {
        let items = [tr("Dùng trên máy này, không cần tài khoản", "Use on this device, no account"), tr("Đồng bộ nhiều máy qua server riêng", "Sync devices through your own server")];
        match FuzzySelect::new().with_prompt("KICK Terminal").items(&items).default(0).interact_opt()? {
            Some(0) => drop(vault::go_local(&Vault::default())?),
            Some(_) => login(None)?,
            None => return Ok(()),
        }
    }
    loop {
        let v = vault::load()?;
        let mut items: Vec<String> = v.hosts.iter().map(|h| format!("{}  ({}@{})", h.name, h.user, h.host)).collect();
        let n = items.len();
        items.extend([tr("+ Thêm VPS", "+ Add VPS"), tr("+ Tạo SSH key", "+ New SSH key"), "OpenRouter key", tr("Thoát", "Quit")].map(String::from));
        let Some(i) = FuzzySelect::new().with_prompt("KICK Terminal").items(&items).default(0).interact_opt()? else {
            return Ok(());
        };
        let r = match i.checked_sub(n) {
            None => connect(&v, &v.hosts[i].name).await,
            Some(0) => add(),
            Some(1) => Input::<String>::new().with_prompt(tr("Tên key", "Key name")).interact_text().map_err(Into::into).and_then(|name| keygen(&name)),
            Some(2) => ai_key(),
            _ => return Ok(()),
        };
        if let Err(e) = r {
            eprintln!("\x1b[31m{}: {e:#}\x1b[0m", tr("lỗi", "error"));
        }
    }
}

fn keygen(name: &str) -> Result<()> {
    let k = vault::keygen(name)?;
    let (public, private) = (k.public_key.clone(), k.private_key.clone());
    edit(|v| {
        v.keys.retain(|x| x.name != k.name);
        v.keys.push(k);
        Ok(())
    })?;
    Ok(println!("public key ({} kick push-key {name} <vps>):\n{public}\n\nprivate key ({}):\n{private}", tr("dán vào VPS hoặc dùng:", "paste it on the VPS or run:"), tr("không gửi cho ai", "never share it")))
}

async fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] => menu().await,
        ["help" | "-h" | "--help"] => Ok(println!("{}", tr(HELP, HELP_EN))),
        ["login" | "setup"] => login(None),
        ["login", url] => login(Some(url)),
        ["local"] => {
            let v = if vault::ready() { vault::load_fresh()? } else { Vault::default() };
            let v = vault::go_local(&v)?;
            Ok(println!("{}. {} VPS, {} key", tr("vault chỉ lưu trên máy này", "vault now lives on this device only"), v.hosts.len(), v.keys.len()))
        }
        ["accounts"] => accounts(),
        ["accounts", "rm", email] => delete_account(email),
        ["ls"] => {
            let v = vault::load()?;
            v.hosts.iter().for_each(|h| println!("{:<16} {}@{}:{}  {}", h.name, h.user, h.host, h.port, if h.key.is_empty() { "pass".into() } else { format!("key:{}", h.key) }));
            v.keys.iter().for_each(|k| println!("key {:<12} {}", k.name, k.public_key));
            Ok(())
        }
        ["add"] => add(),
        ["rm", name] => edit(|v| {
            let n = v.hosts.len();
            v.hosts.retain(|h| h.name != *name);
            if n == v.hosts.len() { bail!("{} {name}", tr("không có", "no such host")) }
            Ok(())
        }),
        ["keygen", name] => keygen(name),
        ["import", name, file] => {
            let k = vault::import_key(name, "", &std::fs::read_to_string(file)?)?;
            edit(|v| {
                v.keys.retain(|x| x.name != k.name);
                v.keys.push(k);
                Ok(())
            })
        }
        ["pub", name] => Ok(println!("{}", find_key(&vault::load()?, name)?.public_key)),
        ["push-key", key, host] => push_key(key, host).await,
        ["ai-key"] => ai_key(),
        ["ai", q @ ..] if !q.is_empty() => ai(&q.join(" ")),
        [name] => connect(&vault::load()?, name).await,
        _ => Ok(println!("{}", tr(HELP, HELP_EN))),
    }
}

fn edit(f: impl FnOnce(&mut Vault) -> Result<()>) -> Result<()> {
    let mut v = vault::load_fresh()?;
    f(&mut v)?;
    vault::save(&v)?;
    profiles(&v);
    Ok(())
}

fn find_key<'a>(v: &'a Vault, name: &str) -> Result<&'a vault::Key> {
    v.keys.iter().find(|k| k.name == name).ok_or_else(|| anyhow!("{} {name}", tr("không có key", "no such key")))
}

fn find<'a>(v: &'a Vault, name: &str) -> Result<(&'a Host, Option<&'a vault::Key>)> {
    let h = v.hosts.iter().find(|h| h.name == name).ok_or_else(|| anyhow!("{} {name}", tr("không có VPS", "no such VPS")))?;
    let k = if h.key.is_empty() { None } else { Some(find_key(v, &h.key)?) };
    Ok((h, k))
}

async fn connect(v: &Vault, name: &str) -> Result<()> {
    let (h, k) = find(v, name)?;
    print!("\x1b]0;{name}\x07");
    ssh::run(h, k).await
}

fn login(url: Option<&str>) -> Result<()> {
    match url {
        Some(u) => vault::set_api(u)?,
        None if vault::saved_api().is_empty() => vault::set_api(&Input::<String>::new().with_prompt(tr("Địa chỉ server", "Server address")).interact_text()?)?,
        None => {}
    }
    let email = vault::login()?;
    println!("{}: {email}", tr("đã đăng nhập", "signed in"));
    let v = match vault::go_cloud() {
        Err(e) if e.to_string().contains(vault::need_master()) => {
            vault::set_secret("master", &Password::new().with_prompt(vault::need_master()).interact()?)?;
            vault::go_cloud()?
        }
        r => r?,
    };
    vault::save(&v)?;
    profiles(&v);
    println!("{}. {} VPS, {} key", tr("xong", "done"), v.hosts.len(), v.keys.len());
    Ok(())
}

fn accounts() -> Result<()> {
    let (code, text) = vault::call("GET", "/admin/accounts", None)?;
    if code != 200 {
        bail!("{} {code}", tr("lỗi", "error"));
    }
    let list: serde_json::Value = serde_json::from_str(&text)?;
    for a in list.as_array().into_iter().flatten() {
        println!("{:<32} {:>8} B  {}", a["email"].as_str().unwrap_or(""), a["size"], a["updated"].as_str().unwrap_or(""));
    }
    Ok(())
}

fn delete_account(email: &str) -> Result<()> {
    let prompt = if is_en() { format!("Delete the whole vault of {email}? Type the email to confirm") } else { format!("Xoá toàn bộ vault của {email}? Gõ lại email để xác nhận") };
    let typed: String = Input::new().with_prompt(prompt).interact_text()?;
    if typed != email {
        bail!(tr("không khớp, huỷ", "does not match, cancelled"));
    }
    vault::call("DELETE", &format!("/admin/accounts/{email}"), None)?;
    Ok(println!("{} {email}", tr("đã xoá vault", "deleted vault")))
}

fn add() -> Result<()> {
    let name: String = Input::new().with_prompt(tr("Tên", "Name")).interact_text()?;
    let host: String = Input::new().with_prompt("IP / domain").interact_text()?;
    let port: u16 = Input::new().with_prompt("Port").default(22).interact_text()?;
    let user: String = Input::new().with_prompt("User").default("root".into()).interact_text()?;
    let v = vault::load()?;
    let mut opts = vec![tr("Mật khẩu", "Password").to_string()];
    opts.extend(v.keys.iter().map(|k| format!("Key: {}", k.name)));
    let i = Select::new().with_prompt(tr("Đăng nhập bằng", "Sign in with")).items(&opts).default(0).interact()?;
    let (password, key) = if i == 0 {
        (Password::new().with_prompt(tr("Mật khẩu", "Password")).interact()?, String::new())
    } else {
        (String::new(), v.keys[i - 1].name.clone())
    };
    let tmux = Confirm::new().with_prompt(tr("Giữ phiên bằng tmux (thoát app code vẫn chạy)", "Keep the session in tmux (code keeps running after you quit)")).default(true).interact()?;
    let h = Host { name, host, port, user, password, key, tmux };
    edit(|v| {
        v.hosts.retain(|x| x.name != h.name);
        v.hosts.push(h);
        Ok(())
    })
}

async fn push_key(key: &str, host: &str) -> Result<()> {
    let v = vault::load()?;
    let (h, k) = find(&v, host)?;
    let public = find_key(&v, key)?.public_key.clone();
    let cmd = format!(
        "mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF '{public}' ~/.ssh/authorized_keys || echo '{public}' >> ~/.ssh/authorized_keys)"
    );
    ssh::exec(h, k, &cmd).await?;
    let (key, host) = (key.to_string(), host.to_string());
    edit(|v| {
        v.hosts.iter_mut().filter(|h| h.name == host).for_each(|h| h.key = key.clone());
        Ok(())
    })?;
    Ok(if is_en() { println!("installed key {key} on {host}, {host} now uses the key") } else { println!("đã cài key {key} lên {host}, từ giờ {host} dùng key") })
}

fn ai(q: &str) -> Result<()> {
    Ok(println!("{}", vault::ask(&vault::load()?, q)?))
}

fn ai_key() -> Result<()> {
    let key = Password::new().with_prompt(tr("OpenRouter key (Enter = giữ nguyên)", "OpenRouter key (Enter = keep)")).allow_empty_password(true).interact()?;
    let model: String = Input::new().with_prompt("Model").default(vault::load()?.model).allow_empty(true).interact_text()?;
    edit(|v| {
        if !key.is_empty() {
            v.openrouter_key = key;
        }
        v.model = if model.is_empty() { DEFAULT_MODEL.into() } else { model };
        Ok(())
    })
}

// Mỗi VPS thành 1 profile trong menu ▼ của Windows Terminal
fn profiles(v: &Vault) {
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("Microsoft/Windows Terminal/Fragments/KICK")) else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    let list: Vec<_> = v.hosts.iter().map(|h| serde_json::json!({
        "name": format!("KICK · {}", h.name),
        "commandline": format!("\"{}\" {}", exe.display(), h.name),
        "tabTitle": h.name,
        "suppressApplicationTitle": true,
        "icon": "⚡",
        "background": "#131313",
        "foreground": "#FEFEFE",
        "cursorColor": "#7C6DFF",
        "selectionBackground": "#7C6DFF",
    })).collect();
    std::fs::create_dir_all(&dir).ok();
    std::fs::write(dir.join("hosts.json"), serde_json::json!({ "profiles": list }).to_string()).ok();
}
