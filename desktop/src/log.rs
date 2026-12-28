use chrono::Local;
use kick::vault;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

const MAX: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub at: String,
    pub bad: bool,
    pub what: String,
    pub on: String,
}

fn path() -> PathBuf {
    vault::dir().join("history.tsv")
}

pub fn demo() -> bool {
    std::env::var_os("KICK_TEST_DEMO").is_some()
}

impl Entry {
    pub fn new(bad: bool, what: &str, on: &str) -> Self {
        let clean = |s: &str| s.replace(|c: char| c.is_control(), " ");
        Entry { at: Local::now().format("%d/%m/%Y %H:%M:%S").to_string(), bad, what: clean(what), on: clean(on) }
    }

    fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}\n", self.at, self.bad as u8, self.what, self.on)
    }

    fn parse(l: &str) -> Option<Self> {
        let mut p = l.splitn(4, '\t').map(String::from);
        Some(Entry { at: p.next()?, bad: p.next()? == "1", what: p.next()?, on: p.next()? })
    }
}

pub fn add(e: &Entry) {
    if demo() {
        return;
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path()) {
        f.write_all(e.line().as_bytes()).ok();
    }
}

pub fn load() -> Vec<Entry> {
    if demo() {
        return vec![];
    }
    let mut v: Vec<_> = fs::read_to_string(path()).unwrap_or_default().lines().filter_map(Entry::parse).collect();
    if v.len() > MAX {
        v.drain(..v.len() - MAX);
        fs::write(path(), v.iter().map(Entry::line).collect::<String>()).ok();
    }
    v
}

pub fn clear() {
    if !demo() {
        fs::remove_file(path()).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line() {
        let e = Entry::new(true, "a\tb\nc", "vps\t1");
        assert_eq!(e.what, "a b c");
        assert_eq!(Entry::parse(e.line().trim_end_matches('\n')), Some(e));
        assert_eq!(Entry::parse("hỏng"), None);
    }
}
