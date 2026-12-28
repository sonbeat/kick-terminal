// Dùng kho mật khẩu của máy: cargo test -p kick --test modes -- --ignored
use kick::vault::{self, Host, Vault};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}};

fn server(store: Arc<Mutex<Option<String>>>, deny: Arc<AtomicBool>) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let (mut req, mut buf) = (vec![], [0u8; 4096]);
            let (head, body) = loop {
                let n = s.read(&mut buf).unwrap();
                req.extend(&buf[..n]);
                let t = String::from_utf8_lossy(&req).into_owned();
                if let Some((h, b)) = t.split_once("\r\n\r\n") {
                    let len = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                    if b.len() >= len {
                        break (h.to_string(), b.to_string());
                    }
                }
                assert!(n > 0);
            };
            let mut g = store.lock().unwrap();
            let (code, out) = match head.split(" HTTP").next().unwrap() {
                _ if deny.load(SeqCst) => (403, r#"{"error":"no"}"#.to_string()),
                "GET /api/v1/vault/key" => (200, r#"{"key":"khoa-tai-khoan"}"#.into()),
                "GET /api/v1/vault" => g.clone().map_or((404, String::new()), |v| (200, v)),
                "PUT /api/v1/vault" => {
                    *g = Some(body);
                    (200, String::new())
                }
                x => panic!("{x}"),
            };
            write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).unwrap();
        }
    });
    url
}

#[test]
#[ignore]
fn local_va_sync() {
    let home = std::env::temp_dir().join(format!("kick-modes-{}", std::process::id()));
    let (store, deny) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
    unsafe {
        std::env::set_var("KICK_HOME", &home);
        std::env::set_var("KICK_API", server(store.clone(), deny.clone()));
    }
    let hosts = || vault::load().unwrap().hosts.iter().map(|h| h.name.clone()).collect::<Vec<_>>();
    let host = |n: &str| Host { name: n.into(), host: "1.2.3.4".into(), port: 22, user: "root".into(), password: "bi-mat".into(), ..Default::default() };
    assert!(!vault::ready());

    vault::go_local(&Vault::default()).unwrap();
    vault::save(&Vault { hosts: vec![host("may-nha")], ..Default::default() }).unwrap();
    assert!(vault::is_local() && hosts() == ["may-nha"]);
    assert!(!std::fs::read_to_string(home.join("local.kick")).unwrap().contains("bi-mat"));
    assert!(store.lock().unwrap().is_none());

    // server từ chối: vẫn còn vault trên máy
    deny.store(true, SeqCst);
    vault::set_secret("session", "t").unwrap();
    assert!(vault::go_cloud().is_err());
    assert!(vault::is_local() && hosts() == ["may-nha"]);
    deny.store(false, SeqCst);

    vault::set_secret("session", "t").unwrap();
    vault::go_cloud().unwrap();
    assert!(!vault::is_local() && !home.join("local.kick").exists() && hosts() == ["may-nha"]);
    vault::save(&Vault { hosts: vec![host("may-nha"), host("vps")], ..Default::default() }).unwrap();

    vault::go_local(&vault::load_fresh().unwrap()).unwrap();
    assert!(vault::is_local() && hosts() == ["may-nha", "vps"]);
    assert!(store.lock().unwrap().is_some());

    // mất khoá thì báo lỗi, không ghi đè
    let before = std::fs::read(home.join("local.kick")).unwrap();
    vault::del_secret("lkey");
    assert!(vault::load().is_err() && vault::save(&Vault::default()).is_err());
    assert_eq!(before, std::fs::read(home.join("local.kick")).unwrap());
    ["session", "vkey", "master", "lkey"].iter().for_each(|s| vault::del_secret(s));
    std::fs::remove_dir_all(home).unwrap();
}
