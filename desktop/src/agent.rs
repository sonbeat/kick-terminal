const SYSTEM: &str = "You operate a Linux server through the user's SSH terminal, step by step. \
Each turn: one short sentence saying what you do, then exactly ONE ```bash``` block with a command that runs as-is. \
Commands must be non-interactive (apt-get -y, DEBIAN_FRONTEND=noninteractive, --no-pager; never vim, nano, less, top, watch); chain with && when needed. \
After each command you get the exit code and the terminal screen (ignore the [kick#N:code] markers). \
Check the OS first when it matters. If you don't know how to install something, read its website or GitHub README with curl, or ask the user. \
When the task is done, or the user must decide something, reply without a code block. Reply in the user's language, very short.";

/// Cài nhanh: tên, lệnh chính thức, việc sau khi cài
pub const RECIPES: [(&str, &str, &str); 5] = [
    ("Litepod", "curl -fsSL https://litepod.sh/install.sh | bash", "needs 1 CPU, 800 MB RAM minimum; at the end show the panel URL"),
    ("Coolify", "curl -fsSL https://cdn.coollabs.io/coolify/install.sh | sudo bash", "needs 2 CPU, 2 GB RAM, 10 GB disk; at the end show the panel URL (port 8000)"),
    ("Dokploy", "curl -sSL https://dokploy.com/install.sh | sh", "run as root on a non-container Linux; ports 80, 443, 3000 must be free; at the end show the panel URL (port 3000)"),
    ("Claude Code", "curl -fsSL https://claude.ai/install.sh | bash", "afterwards make sure ~/.local/bin is in PATH, then tell the user to run `claude` to sign in"),
    ("OpenClaw", "curl -fsSL https://openclaw.ai/install.sh | bash -s -- --no-onboard", "afterwards tell the user to run `openclaw onboard --install-daemon` to finish setup"),
];

pub fn recipe(i: usize) -> String {
    let (name, cmd, note) = RECIPES[i];
    match kick::is_en() {
        true => format!("Install {name} for me. Official installer: `{cmd}`. Notes: {note}."),
        false => format!("Cài {name} giúp tôi. Lệnh cài chính thức: `{cmd}`. Lưu ý (trả lời tiếng Việt): {note}."),
    }
}

#[derive(Default)]
pub struct Agent {
    pub input: String,
    pub msgs: Vec<(String, String)>,
    pub note: String,
    pub err: bool,
    pub cmd: Option<String>,
    pub step: u32,
    pub running: bool,
    pub busy: bool,
    pub want: bool,
    pub focus: bool,
    pub h: f32,
}

impl Agent {
    pub fn say(&mut self, text: &str, screen: &str) {
        if self.msgs.is_empty() {
            self.msgs.push(("system".into(), SYSTEM.into()));
        }
        self.msgs.push(("user".into(), format!("{text}\n\nTerminal:\n```\n{screen}\n```")));
        self.cmd = None;
        self.note.clear();
        self.want = true;
    }

    pub fn reply(&mut self, r: Result<String, String>) {
        self.busy = false;
        self.err = r.is_err();
        match r {
            Ok(a) => {
                (self.note, self.cmd) = parse(&a);
                self.msgs.push(("assistant".into(), a));
            }
            Err(e) => self.note = e,
        }
    }

    // Lệnh + dấu mốc chạy xong
    pub fn line(&mut self) -> Option<String> {
        let c = self.cmd.take()?;
        // tránh khớp mốc cũ của tmux
        self.step = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() % 900_000 + 100_000);
        self.running = true;
        let c = if c.contains('\n') { format!("{{\n{c}\n}}") } else { c };
        Some(format!("\x15{c}; echo \"[kick#{}:$?]\"\r", self.step).replace('\n', "\r"))
    }

    pub fn check(&mut self, screen: &str) {
        if let Some(code) = exit_code(screen, self.step) {
            self.running = false;
            self.msgs.push(("user".into(), format!("exit {code}\n```\n{screen}\n```")));
            self.want = true;
        }
    }
}

fn parse(a: &str) -> (String, Option<String>) {
    let Some(i) = a.find("```") else { return (a.trim().into(), None) };
    let body = a[i + 3..].split_once('\n').map_or("", |x| x.1);
    let (code, after) = body.split_once("```").unwrap_or((body, ""));
    let note = format!("{}\n{}", a[..i].trim(), after.trim()).trim().to_string();
    let code = code.trim();
    (note, (!code.is_empty()).then(|| code.to_string()))
}

fn exit_code(screen: &str, step: u32) -> Option<i32> {
    let tag = format!("[kick#{step}:");
    screen.match_indices(&tag).find_map(|(i, _)| {
        let rest = &screen[i + tag.len()..];
        rest[..rest.find(']')?].parse().ok()
    })
}

pub fn danger(c: &str) -> bool {
    let c = c.to_lowercase();
    ["rm -rf", "rm -fr", "mkfs", "dd if=", "reboot", "shutdown", "poweroff", "drop database", "drop table", "userdel", "iptables -f", "ufw disable", "> /dev/sd", "chmod -r 777 /", "system prune"].iter().any(|d| c.contains(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent() {
        let (n, c) = parse("Kiểm tra OS.\n```bash\ncat /etc/os-release\n```\n");
        assert_eq!((n.as_str(), c.as_deref()), ("Kiểm tra OS.", Some("cat /etc/os-release")));
        assert_eq!(parse("Xong."), ("Xong.".into(), None));
        assert_eq!(exit_code("$ ls; echo \"[kick#2:$?]\"\na\n[kick#2:127]\n$", 2), Some(127));
        assert_eq!(exit_code("$ ls; echo \"[kick#2:$?]\"", 2), None);
        let mut a = Agent { cmd: Some("a\nb".into()), ..Default::default() };
        let l = a.line().unwrap();
        assert_eq!(l, format!("\x15{{\ra\rb\r}}; echo \"[kick#{}:$?]\"\r", a.step));
        assert!(danger("sudo rm -rf /var/x") && !danger("ls -la"));
    }
}
