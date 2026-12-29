use crate::vault::{Host, Key};
use anyhow::{Result, bail};
use russh::keys::known_hosts::{known_host_keys_path, learn_known_hosts_path};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate, decode_secret_key};
use russh::{ChannelMsg, client};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

pub const TMUX: &str = "command -v tmux >/dev/null || for p in apt-get dnf yum apk; do command -v $p >/dev/null && { $p install -y tmux || sudo -n $p install -y tmux; } >/dev/null 2>&1 && break; done; \
command -v tmux >/dev/null && exec tmux -u new -A -s kick \\; set -g mouse on \\; set -g history-limit 50000 \\; set -sg escape-time 10; exec $SHELL -l";

type At = (String, u16);

pub struct Trust(At);

// khoá lạ vừa bị chặn, chờ user duyệt
static REFUSED: LazyLock<Mutex<HashMap<At, PublicKey>>> = LazyLock::new(Default::default);

fn known() -> PathBuf {
    crate::vault::dir().join("known_hosts")
}

fn at(host: &str, port: u16) -> At {
    (host.to_lowercase(), port)
}

// lần đầu thì nhớ, sau đó phải đúng khoá cũ
fn check(file: &Path, (host, port): &At, key: &PublicKey) -> Result<bool, russh::keys::Error> {
    let old = known_host_keys_path(host, *port, file)?;
    if old.is_empty() {
        learn_known_hosts_path(host, *port, key, file)?;
        return Ok(true);
    }
    Ok(old.iter().any(|(_, k)| k.key_data() == key.key_data()))
}

fn replace(file: &Path, (host, port): &At, key: &PublicKey) -> Result<()> {
    let tag = if *port == 22 { host.clone() } else { format!("[{host}]:{port}") };
    let old = std::fs::read_to_string(file).unwrap_or_default();
    let keep: String = old.lines().filter(|l| l.split(' ').next() != Some(&tag)).map(|l| format!("{l}\n")).collect();
    std::fs::write(file, keep)?;
    Ok(learn_known_hosts_path(host, *port, key, file)?)
}

/// Tin khoá mới của máy chủ (khoá vừa bị chặn)
pub fn trust(host: &str, port: u16) -> Result<()> {
    let at = at(host, port);
    match REFUSED.lock().unwrap().remove(&at) {
        Some(k) => replace(&known(), &at, &k),
        None => Ok(()),
    }
}

pub fn key_changed(e: &str) -> bool {
    e.starts_with(changed())
}

fn changed() -> &'static str {
    crate::tr("Khoá máy chủ đã đổi", "Host key changed")
}

impl client::Handler for Trust {
    type Error = russh::Error;
    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(c) => PublicKey::from(c.public_key().clone()),
        };
        let ok = check(&known(), &self.0, &key)?;
        if !ok {
            REFUSED.lock().unwrap().insert(self.0.clone(), key);
        }
        Ok(ok)
    }
}

pub async fn connect(h: &Host, key: Option<&Key>) -> Result<client::Handle<Trust>> {
    let cfg = client::Config {
        inactivity_timeout: None,
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 4,
        nodelay: true,
        ..Default::default()
    };
    let at = at(&h.host, h.port);
    let mut s = match tokio::time::timeout(
        Duration::from_secs(15),
        client::connect(Arc::new(cfg), (h.host.as_str(), h.port), Trust(at.clone())),
    )
    .await?
    {
        Err(russh::Error::UnknownKey) => {
            let print = REFUSED.lock().unwrap().get(&at).map(|k| k.fingerprint(HashAlg::Sha256).to_string());
            bail!("{} ({})", changed(), print.unwrap_or_default())
        }
        r => r?,
    };
    let ok = match key {
        Some(k) => {
            let pk = decode_secret_key(&k.private_key, None)?;
            let hash = s.best_supported_rsa_hash().await?.flatten();
            s.authenticate_publickey(&h.user, PrivateKeyWithHashAlg::new(Arc::new(pk), hash)).await?.success()
        }
        None => s.authenticate_password(&h.user, &h.password).await?.success(),
    };
    if !ok {
        bail!(crate::tr("sai user/pass hoặc key", "wrong user/password or key"));
    }
    Ok(s)
}

pub async fn exec(h: &Host, key: Option<&Key>, cmd: &str) -> Result<()> {
    match output(h, key, cmd, Duration::from_secs(60)).await?.1 {
        Some(0) => Ok(()),
        Some(c) => bail!("{} {c}", crate::tr("lệnh lỗi, exit", "command failed, exit")),
        None => bail!(crate::tr("mất kết nối", "connection lost")),
    }
}

const KEEP: usize = 1 << 20;

/// stdout + stderr (1 MB cuối), mã thoát
pub async fn output(h: &Host, key: Option<&Key>, cmd: &str, limit: Duration) -> Result<(String, Option<u32>)> {
    let s = connect(h, key).await?;
    let mut ch = s.channel_open_session().await?;
    ch.exec(true, cmd).await?;
    ch.eof().await?;
    let (mut out, mut code) = (Vec::new(), None);
    let end = tokio::time::Instant::now() + limit;
    loop {
        // có mã thoát rồi thì chờ nốt chữ
        let till = if code.is_some() { tokio::time::Instant::now() + Duration::from_secs(1) } else { end };
        match tokio::time::timeout_at(till, ch.wait()).await {
            Ok(Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. })) => {
                out.extend_from_slice(&data);
                if out.len() > 2 * KEEP {
                    out.drain(..out.len() - KEEP);
                }
            }
            Ok(Some(ChannelMsg::ExitStatus { exit_status })) => code = Some(exit_status),
            Ok(Some(ChannelMsg::Failure)) => bail!(crate::tr("máy chủ không cho chạy lệnh", "the host refused to run the command")),
            Ok(Some(ChannelMsg::Close) | None) | Err(_) => break,
            Ok(Some(_)) => {}
        }
    }
    Ok((String::from_utf8_lossy(&out).into_owned(), code))
}

pub async fn run(h: &Host, key: Option<&Key>) -> Result<()> {
    let _raw = term::Raw::on()?;
    let (tx, mut input) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || term::read_input(tx));
    let mut connected = false;
    let mut wait = 1;
    loop {
        match session(h, key, &mut input, &mut connected).await {
            Ok(()) => return Ok(()),
            Err(e) if !connected || key_changed(&e.to_string()) => return Err(e),
            Err(e) => {
                let msg = if crate::is_en() { format!("connection lost: {e}. Retrying in {wait}s (Ctrl+C to quit)") } else { format!("mất kết nối: {e}. Nối lại sau {wait}s (Ctrl+C để thoát)") };
                term::write(format!("\r\n\x1b[33m[kick] {msg}\x1b[0m\r\n").as_bytes());
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                    Some(b) = input.recv() => if b.contains(&3) { return Ok(()) },
                }
                wait = (wait * 2).min(20);
            }
        }
    }
}

async fn session(h: &Host, key: Option<&Key>, input: &mut mpsc::Receiver<Vec<u8>>, connected: &mut bool) -> Result<()> {
    let s = connect(h, key).await?;
    let mut ch = s.channel_open_session().await?;
    let mut size = crossterm::terminal::size()?;
    ch.request_pty(false, "xterm-256color", size.0 as u32, size.1 as u32, 0, 0, &[]).await?;
    if h.tmux {
        ch.exec(true, TMUX).await?;
    } else {
        ch.request_shell(true).await?;
    }
    *connected = true;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        tokio::select! {
            Some(b) = input.recv() => ch.data(&b[..]).await?,
            _ = tick.tick() => {
                let n = crossterm::terminal::size()?;
                if n != size {
                    size = n;
                    ch.window_change(n.0 as u32, n.1 as u32, 0, 0).await?;
                }
            }
            m = ch.wait() => match m {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => term::write(&data),
                Some(ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } | ChannelMsg::Close) => return Ok(()),
                Some(_) => {}
                None => bail!(crate::tr("đứt kết nối", "connection dropped")),
            },
        }
    }
}

mod term {
    use tokio::sync::mpsc::Sender;

    pub struct Raw {
        #[cfg(windows)]
        modes: (u32, u32),
    }

    impl Drop for Raw {
        fn drop(&mut self) {
            write(b"\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?25h\r\n");
            crossterm::terminal::disable_raw_mode().ok();
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Console::*;
                SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), self.modes.0);
                SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), self.modes.1);
            }
        }
    }

    #[cfg(not(windows))]
    impl Raw {
        pub fn on() -> anyhow::Result<Self> {
            crossterm::terminal::enable_raw_mode()?;
            Ok(Raw {})
        }
    }

    #[cfg(not(windows))]
    pub fn write(b: &[u8]) {
        use std::io::Write;
        let mut o = std::io::stdout().lock();
        o.write_all(b).ok();
        o.flush().ok();
    }

    #[cfg(not(windows))]
    pub fn read_input(tx: Sender<Vec<u8>>) {
        use std::io::Read;
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = std::io::stdin().read(&mut buf) {
            if tx.blocking_send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    }

    #[cfg(windows)]
    use windows_sys::Win32::System::Console::*;

    #[cfg(windows)]
    impl Raw {
        pub fn on() -> anyhow::Result<Self> {
            unsafe {
                let (i, o) = (GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE));
                let (mut mi, mut mo) = (0, 0);
                GetConsoleMode(i, &mut mi);
                GetConsoleMode(o, &mut mo);
                crossterm::terminal::enable_raw_mode()?;
                let mut ri = 0;
                GetConsoleMode(i, &mut ri);
                SetConsoleMode(i, ri | ENABLE_VIRTUAL_TERMINAL_INPUT);
                SetConsoleMode(o, mo | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN);
                SetConsoleOutputCP(65001);
                Ok(Raw { modes: (mi, mo) })
            }
        }
    }

    #[cfg(windows)]
    pub fn write(b: &[u8]) {
        let mut n = 0;
        unsafe {
            windows_sys::Win32::Storage::FileSystem::WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), b.as_ptr(), b.len() as u32, &mut n, std::ptr::null_mut());
        }
    }

    #[cfg(windows)]
    pub fn read_input(tx: Sender<Vec<u8>>) {
        let mut buf = [0u16; 1024];
        let mut carry: Option<u16> = None;
        loop {
            let mut n = 0u32;
            let off = carry.is_some() as usize;
            if let Some(c) = carry.take() {
                buf[0] = c;
            }
            let ok = unsafe {
                ReadConsoleW(GetStdHandle(STD_INPUT_HANDLE), buf[off..].as_mut_ptr().cast(), (buf.len() - off) as u32, &mut n, std::ptr::null())
            };
            if ok == 0 {
                break;
            }
            let mut len = off + n as usize;
            if len > 0 && (0xD800..0xDC00).contains(&buf[len - 1]) {
                len -= 1;
                carry = Some(buf[len]);
            }
            if len > 0 && tx.blocking_send(String::from_utf16_lossy(&buf[..len]).into_bytes()).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_key() {
        let new = || PublicKey::from_openssh(&crate::vault::keygen("t").unwrap().public_key).unwrap();
        let (a, b) = (new(), new());
        let f = std::env::temp_dir().join(format!("kick-known-{}", std::process::id()));
        std::fs::remove_file(&f).ok();
        let (x, y) = (at("Web.example.com", 22), at("web.example.com", 2222));
        assert!(check(&f, &x, &a).unwrap());
        assert!(check(&f, &x, &a).unwrap());
        assert!(!check(&f, &x, &b).unwrap());
        assert!(check(&f, &y, &b).unwrap());
        // khác loại khoá cũng phải chặn
        let ec = PublicKey::from_openssh("ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=").unwrap();
        assert!(!check(&f, &x, &ec).unwrap());
        replace(&f, &x, &b).unwrap();
        assert!(check(&f, &x, &b).unwrap() && !check(&f, &x, &a).unwrap());
        assert!(check(&f, &y, &b).unwrap() && !check(&f, &y, &a).unwrap());
        std::fs::remove_file(f).ok();
    }
}
