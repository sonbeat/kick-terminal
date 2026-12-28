use crate::theme::*;
use crate::ui::{Kind, button, field_w, icon_button};
use anyhow::{Result, bail};
use eframe::egui::*;
use egui_phosphor::regular as ic;
use kick::vault::{Host, Key as SshKey};
use kick::{ssh, tr};
use russh_sftp::client::SftpSession;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const ROW: f32 = 36.0;

#[derive(Clone, Debug)]
pub struct Item {
    name: String,
    dir: bool,
    link: bool,
    size: u64,
    mtime: u32,
}

#[derive(Clone)]
pub enum Op {
    Open(String),
    Up(String, Vec<PathBuf>),
    Down(String, Vec<String>, PathBuf),
    Mkdir(String, String),
    Rename(String, String, String),
    Delete(String, Vec<String>),
}

pub enum Ask {
    Overwrite(Op, String),
    Delete(Op, String, bool),
}

type Event = (bool, &'static str, String);

#[derive(Default)]
struct Shared {
    path: String,
    items: Vec<Item>,
    busy: bool,
    job: Option<(String, u64, u64)>,
    msg: Option<(bool, String)>,
    log: Vec<Event>,
}

struct Io<'a> {
    s: &'a SftpSession,
    sh: &'a Mutex<Shared>,
    stop: &'a AtomicBool,
    ctx: &'a Context,
}

pub struct Files {
    sh: Arc<Mutex<Shared>>,
    tx: UnboundedSender<Op>,
    stop: Arc<AtomicBool>,
    local: Local,
    left: Pane,
    right: Pane,
    was_busy: bool,
    naming: Option<(Option<String>, String)>,
    focus: bool,
}

#[derive(Default)]
struct Pane {
    sel: BTreeSet<String>,
    last: Option<usize>,
    seen: String,
    path: String,
}

/// Cột trái: thư mục trên máy, dir trống = danh sách ổ đĩa
struct Local {
    dir: PathBuf,
    items: Vec<Item>,
}

/// Đang kéo từ cột nào
#[derive(Clone, Copy, PartialEq)]
enum From {
    Local,
    Host,
}

impl Drop for Files {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

fn parent(p: &str) -> String {
    match p.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((d, _)) => d.into(),
    }
}

/// Tên từ server không đáng tin: chặn ../, ký tự cấm
fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let s = s.trim_end_matches(['.', ' ']);
    let stem = s.split('.').next().unwrap_or("").to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    if s.is_empty() || reserved { format!("_{s}") } else { s.into() }
}

/// Không ghi đè file có sẵn trên máy
fn free(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = name.rsplit_once('.').filter(|x| !x.0.is_empty()).map(|(a, b)| (a, format!(".{b}"))).unwrap_or((name, String::new()));
    (1..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap()
}

fn sort(items: &mut [Item]) {
    items.sort_by_cached_key(|i| (!i.dir, i.name.to_lowercase()));
}

fn drives() -> Vec<Item> {
    #[cfg(windows)]
    let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    #[cfg(not(windows))]
    let mask = 0u32;
    (0..26u8).filter(|i| mask >> i & 1 == 1).map(|i| Item { name: format!("{}:\\", (b'A' + i) as char), dir: true, link: false, size: 0, mtime: 0 }).collect()
}

impl Local {
    fn go(&mut self, dir: PathBuf) -> Result<()> {
        if cfg!(windows) && dir.as_os_str().is_empty() {
            (self.dir, self.items) = (dir, drives());
            return Ok(());
        }
        if !dir.is_absolute() { bail!("{}: {}", dir.display(), tr("cần đường dẫn đầy đủ", "needs a full path")) }
        let mut items = vec![];
        for e in std::fs::read_dir(&dir).map_err(|e| anyhow::anyhow!("{}: {e}", dir.display()))?.flatten() {
            let Ok(m) = std::fs::metadata(e.path()).or_else(|_| e.metadata()) else { continue };
            let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as u32);
            items.push(Item { name: e.file_name().to_string_lossy().into_owned(), dir: m.is_dir(), link: false, size: m.len(), mtime });
        }
        sort(&mut items);
        (self.dir, self.items) = (dir, items);
        Ok(())
    }

    fn up(&self) -> PathBuf {
        match self.dir.parent() {
            Some(p) => p.into(),
            None if cfg!(windows) => PathBuf::new(),
            None => self.dir.clone(),
        }
    }
}

impl Pane {
    fn sync(&mut self, dir: &str, items: &[Item]) -> bool {
        let moved = dir != self.seen;
        if moved {
            *self = Pane { seen: dir.into(), path: dir.into(), ..Default::default() };
        }
        self.sel.retain(|n| items.iter().any(|i| i.name == *n));
        moved
    }

    fn names(&self) -> Vec<String> {
        self.sel.iter().cloned().collect()
    }

    /// Trả về dòng vừa bấm đúp
    fn list(&mut self, ui: &mut Ui, items: &[Item], from: From, empty: &str) -> Option<usize> {
        let mut open = None;
        let wide = ui.available_width() > 460.0;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        // tên, mép phải cỡ, ngày sửa
        let cols = |r: Rect| if wide { (r.left() + 40.0, r.right() - 156.0, r.right() - 128.0) } else { (r.left() + 40.0, r.right() - 10.0, r.right()) };
        let (x0, x1, x2) = cols(head);
        let mut heads = vec![(x0, Align2::LEFT_CENTER, tr("Tên", "Name")), (x1, Align2::RIGHT_CENTER, tr("Cỡ", "Size"))];
        if wide {
            heads.push((x2, Align2::LEFT_CENTER, tr("Sửa lúc", "Modified")));
        }
        for (x, a, t) in heads {
            ui.painter().text(pos2(x, head.center().y), a, t, medium(12.5), pal().muted);
        }
        ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, pal().border));
        if items.is_empty() {
            ui.add_space(18.0);
            ui.label(RichText::new(empty).color(pal().muted));
            return None;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().id_salt((from == From::Host, &self.seen)).auto_shrink(false).show_rows(ui, ROW, items.len(), |ui, range| {
            for i in range {
                let it = &items[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click_and_drag());
                if resp.drag_started_by(PointerButton::Primary) {
                    if !self.sel.contains(&it.name) {
                        self.sel = BTreeSet::from([it.name.clone()]);
                    }
                    DragAndDrop::set_payload(ui.ctx(), from);
                }
                let on = self.sel.contains(&it.name);
                if on || resp.hovered() {
                    ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.0)), 6, if on { pal().accent_bg } else { pal().hover });
                }
                let (p, y, (x0, x1, x2)) = (ui.painter(), r.center().y, cols(r));
                let icon = if it.link { ic::LINK_SIMPLE } else if it.dir { ic::FOLDER } else { ic::FILE };
                p.text(pos2(r.left() + 12.0, y), Align2::LEFT_CENTER, icon, if it.dir { filled(17.0) } else { regular(17.0) }, if it.dir { pal().accent_soft } else { pal().text_soft });
                p.text(pos2(x0, y), Align2::LEFT_CENTER, fit(p, &it.name, &regular(14.0), x1 - 72.0 - x0), regular(14.0), pal().text);
                if !it.dir && !it.link {
                    p.text(pos2(x1, y), Align2::RIGHT_CENTER, size(it.size), regular(12.5), pal().text_soft);
                }
                if let Some(t) = chrono::DateTime::from_timestamp(it.mtime as i64, 0).filter(|_| wide && it.mtime > 0) {
                    p.text(pos2(x2, y), Align2::LEFT_CENTER, t.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M").to_string(), regular(12.5), pal().text_soft);
                }
                if resp.double_clicked() {
                    open = Some(i);
                } else if resp.clicked() {
                    let m = ui.input(|x| x.modifiers);
                    match self.last.filter(|_| m.shift) {
                        Some(a) => self.sel.extend(items[a.min(i)..=a.max(i).min(items.len() - 1)].iter().map(|x| x.name.clone())),
                        None => {
                            if !m.command {
                                self.sel.clear();
                            }
                            if !(m.command && self.sel.remove(&it.name)) {
                                self.sel.insert(it.name.clone());
                            }
                            self.last = Some(i);
                        }
                    }
                }
            }
        });
        open
    }
}

fn size(n: u64) -> String {
    let mut v = n as f64;
    for u in ["B", "KB", "MB", "GB"] {
        if v < 1024.0 {
            return if u == "B" { format!("{n} B") } else { format!("{v:.1} {u}") };
        }
        v /= 1024.0;
    }
    format!("{v:.1} TB")
}

fn many(names: &[String]) -> String {
    match names {
        [one] => one.clone(),
        n => format!("{} {}", n.len(), tr("mục", "items")),
    }
}

impl Io<'_> {
    fn check(&self) -> Result<()> {
        if self.stop.load(Relaxed) { bail!(tr("Đã huỷ", "Cancelled")) }
        Ok(())
    }

    fn start(&self, label: &str, total: u64) {
        self.sh.lock().unwrap().job = Some((label.into(), 0, total));
        self.ctx.request_repaint();
    }

    fn step(&self, n: u64) -> Result<()> {
        if let Some(j) = &mut self.sh.lock().unwrap().job {
            j.1 += n;
        }
        self.ctx.request_repaint_after(Duration::from_millis(60));
        self.check()
    }

    async fn copy(&self, r: &mut (impl AsyncReadExt + Unpin), w: &mut (impl AsyncWriteExt + Unpin)) -> Result<()> {
        let mut buf = vec![0; 256 * 1024];
        loop {
            let n = r.read(&mut buf).await?;
            if n == 0 {
                return Ok(w.shutdown().await?);
            }
            w.write_all(&buf[..n]).await?;
            self.step(n as u64)?;
        }
    }

    async fn list(&self, path: &str) -> Result<()> {
        let path = self.s.canonicalize(if path.is_empty() { "." } else { path }).await?;
        let mut items: Vec<Item> = self.s.read_dir(&path).await?.map(|e| {
            let (m, t) = (e.metadata(), e.file_type());
            Item { name: e.file_name(), dir: t.is_dir(), link: t.is_symlink(), size: m.len(), mtime: m.mtime.unwrap_or(0) }
        }).collect();
        sort(&mut items);
        let mut g = self.sh.lock().unwrap();
        (g.path, g.items) = (path, items);
        Ok(())
    }

    async fn upload(&self, dir: &str, files: &[PathBuf]) -> Result<()> {
        let (mut todo, mut total) = (vec![], 0);
        for f in files {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            todo.push((f.clone(), join(dir, &name)));
        }
        let mut i = 0;
        while i < todo.len() {
            let (l, r) = todo[i].clone();
            let m = std::fs::metadata(&l)?;
            if m.is_dir() {
                for e in std::fs::read_dir(&l)? {
                    let e = e?;
                    if e.file_type()?.is_symlink() && e.path().is_dir() {
                        continue;
                    }
                    todo.push((e.path(), join(&r, &e.file_name().to_string_lossy())));
                }
            } else {
                total += m.len();
            }
            i += 1;
        }
        self.start(tr("Đang tải lên", "Uploading"), total);
        for (l, r) in todo {
            self.check()?;
            if l.is_dir() {
                if self.s.create_dir(&r).await.is_err() && !self.s.metadata(&r).await?.is_dir() {
                    bail!("{} {r}", tr("Không tạo được thư mục", "Could not create folder"));
                }
                continue;
            }
            let mut a = tokio::fs::File::open(&l).await?;
            let mut b = self.s.create(&r).await.map_err(|e| anyhow::anyhow!("{r}: {e}"))?;
            self.copy(&mut a, &mut b).await?;
        }
        Ok(())
    }

    async fn download(&self, dir: &str, names: &[String], dest: &Path) -> Result<()> {
        let (mut todo, mut total) = (vec![], 0);
        for n in names {
            todo.push((join(dir, n), free(dest, &safe(n)), self.s.metadata(join(dir, n)).await?));
        }
        let mut i = 0;
        while i < todo.len() {
            self.check()?;
            let (r, l, m) = todo[i].clone();
            if m.is_dir() {
                for e in self.s.read_dir(&r).await? {
                    let mut m = e.metadata();
                    if e.file_type().is_symlink() {
                        // link thư mục có thể lặp vòng
                        match self.s.metadata(e.path()).await {
                            Ok(t) if !t.is_dir() => m = t,
                            _ => continue,
                        }
                    }
                    todo.push((e.path(), l.join(safe(&e.file_name())), m));
                }
            } else {
                total += m.len();
            }
            i += 1;
        }
        self.start(tr("Đang tải xuống", "Downloading"), total);
        for (r, l, m) in todo {
            self.check()?;
            if m.is_dir() {
                tokio::fs::create_dir_all(&l).await?;
                continue;
            }
            let (dir, name) = (l.parent().unwrap(), l.file_name().unwrap().to_string_lossy().into_owned());
            let part = free(dir, &format!("{name}.part"));
            let mut a = self.s.open(&r).await.map_err(|e| anyhow::anyhow!("{r}: {e}"))?;
            let mut b = tokio::fs::File::create(&part).await?;
            let ok = self.copy(&mut a, &mut b).await;
            drop(b);
            if ok.is_err() {
                tokio::fs::remove_file(&part).await.ok();
                return ok;
            }
            tokio::fs::rename(&part, free(dir, &name)).await?;
        }
        Ok(())
    }

    async fn delete(&self, dir: &str, names: &[String]) -> Result<()> {
        self.start(tr("Đang xoá", "Deleting"), 0);
        for n in names {
            let p = join(dir, n);
            // lstat: link thì chỉ xoá link
            if !self.s.symlink_metadata(&p).await?.is_dir() {
                self.s.remove_file(&p).await?;
                continue;
            }
            let (mut dirs, mut i) = (vec![p], 0);
            while i < dirs.len() {
                for e in self.s.read_dir(&dirs[i]).await? {
                    self.check()?;
                    if e.file_type().is_dir() { dirs.push(e.path()) } else { self.s.remove_file(e.path()).await? }
                }
                i += 1;
            }
            for d in dirs.iter().rev() {
                self.s.remove_dir(d).await?;
            }
        }
        Ok(())
    }

    async fn exec(&self, op: &Op) -> Result<Option<Event>> {
        Ok(Some(match op {
            Op::Open(p) => {
                self.list(p).await?;
                return Ok(None);
            }
            Op::Up(d, f) => {
                self.upload(d, f).await?;
                let names: Vec<_> = f.iter().filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
                (false, tr("Đã tải lên", "Uploaded"), format!("{} → {d}", many(&names)))
            }
            Op::Down(d, n, to) => {
                self.download(d, n, to).await?;
                (false, tr("Đã tải xuống", "Downloaded"), format!("{} → {}", join(d, &many(n)), to.display()))
            }
            Op::Mkdir(d, n) => {
                self.s.create_dir(join(d, n)).await?;
                (false, tr("Đã tạo thư mục", "Folder created"), join(d, n))
            }
            Op::Rename(d, a, b) => {
                if self.s.symlink_metadata(join(d, b)).await.is_ok() { bail!("{b}: {}", tr("đã có tên này", "name already exists")) }
                self.s.rename(join(d, a), join(d, b)).await?;
                (false, tr("Đã đổi tên", "Renamed"), format!("{} → {b}", join(d, a)))
            }
            Op::Delete(d, n) => {
                self.delete(d, n).await?;
                (false, tr("Đã xoá tệp", "Files deleted"), join(d, &many(n)))
            }
        }))
    }
}

async fn open(h: &Host, k: Option<&SshKey>) -> Result<(russh::client::Handle<ssh::Trust>, SftpSession)> {
    let c = ssh::connect(h, k).await?;
    let ch = c.channel_open_session().await?;
    ch.request_subsystem(true, "sftp").await?;
    let s = SftpSession::new(ch.into_stream()).await?;
    s.set_timeout(30);
    Ok((c, s))
}

/// Một việc rồi thôi, cho MCP
pub async fn once(ctx: &Context, h: &Host, k: Option<&SshKey>, op: Op, overwrite: bool, stop: &AtomicBool) -> Result<String> {
    let (_c, s) = open(h, k).await?;
    let sh = Mutex::new(Shared::default());
    if let Op::Up(d, files) = &op
        && !overwrite
    {
        for n in files.iter().filter_map(|f| f.file_name()) {
            let p = join(d, &n.to_string_lossy());
            if s.symlink_metadata(&p).await.is_ok() { bail!("{p} already exists. Ask the user, then pass overwrite=true") }
        }
    }
    if let Some((_, what, on)) = (Io { s: &s, sh: &sh, stop, ctx }).exec(&op).await? {
        return Ok(format!("{what} {on}"));
    }
    let g = sh.into_inner().unwrap();
    let items: Vec<_> = g.items.iter().map(|i| {
        let t = chrono::DateTime::from_timestamp(i.mtime as i64, 0).map(|t| t.to_rfc3339());
        serde_json::json!({"name": i.name, "type": if i.link { "link" } else if i.dir { "folder" } else { "file" }, "size": i.size, "modified": t})
    }).collect();
    Ok(serde_json::json!({"path": g.path, "items": items}).to_string())
}

async fn run(h: Host, k: Option<SshKey>, mut rx: UnboundedReceiver<Op>, sh: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>, ctx: Context) {
    let mut conn = None;
    while let Some(op) = rx.recv().await {
        {
            let mut g = sh.lock().unwrap();
            (g.busy, g.msg) = (true, None);
        }
        ctx.request_repaint();
        if conn.as_ref().is_some_and(|(c, _): &(russh::client::Handle<ssh::Trust>, _)| c.is_closed()) {
            conn = None;
        }
        let mut fail = None;
        if conn.is_none() {
            match open(&h, k.as_ref()).await {
                Ok(c) => conn = Some(c),
                Err(e) => fail = Some(e),
            }
        }
        if let Some((_, s)) = &conn {
            let io = Io { s, sh: &sh, stop: &stop, ctx: &ctx };
            match io.exec(&op).await {
                Ok(None) => {}
                Ok(Some(e)) => {
                    let mut g = sh.lock().unwrap();
                    g.msg = Some((false, format!("{} {}", e.1, e.2)));
                    g.log.push(e);
                }
                Err(e) => fail = Some(e),
            }
            if !matches!(op, Op::Open(_)) {
                let p = sh.lock().unwrap().path.clone();
                io.list(&p).await.ok();
            }
        }
        let mut g = sh.lock().unwrap();
        if let Some(e) = fail {
            let e = format!("{e:#}");
            if !matches!(op, Op::Open(_)) {
                g.log.push((true, tr("SFTP lỗi", "SFTP failed"), e.clone()));
            }
            g.msg = Some((true, e));
        }
        (g.busy, g.job) = (false, None);
        drop(g);
        ctx.request_repaint();
    }
}

impl Files {
    pub fn open(rt: &tokio::runtime::Handle, ctx: &Context, h: Host, k: Option<SshKey>) -> Self {
        let (tx, rx) = unbounded_channel();
        let (sh, stop) = (Arc::new(Mutex::new(Shared::default())), Arc::new(AtomicBool::new(false)));
        rt.spawn(run(h, k, rx, sh.clone(), stop.clone(), ctx.clone()));
        tx.send(Op::Open(String::new())).ok();
        let mut local = Local { dir: PathBuf::new(), items: vec![] };
        local.go(std::env::home_dir().unwrap_or_default()).ok();
        Files { sh, tx, stop, local, left: Pane::default(), right: Pane::default(), was_busy: false, naming: None, focus: false }
    }

    pub fn send(&mut self, op: Op) {
        self.stop.store(false, Relaxed);
        self.tx.send(op).ok();
    }

    pub fn events(&self) -> Vec<Event> {
        std::mem::take(&mut self.sh.lock().unwrap().log)
    }

    fn go(&mut self, dir: PathBuf) {
        if let Err(e) = self.local.go(dir) {
            self.sh.lock().unwrap().msg = Some((true, format!("{e:#}")));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, r: Rect, host: &str, asking: bool) -> Option<Ask> {
        let (dir, items, busy, job, msg) = {
            let g = self.sh.lock().unwrap();
            (g.path.clone(), g.items.clone(), g.busy, g.job.clone(), g.msg.clone())
        };
        if std::mem::replace(&mut self.was_busy, busy) && !busy {
            self.go(self.local.dir.clone());
        }
        self.left.sync(&self.local.dir.to_string_lossy(), &self.local.items);
        if self.right.sync(&dir, &items) {
            self.naming = None;
        }
        let ready = !busy && !dir.is_empty();
        let has_dir = !self.local.dir.as_os_str().is_empty();
        let mut ops: Vec<Op> = vec![];
        let mut ask = None;
        let (mut up, mut down): (Option<Vec<PathBuf>>, Option<Vec<String>>) = (None, None);
        let nav = |ui: &mut Ui, pane: &mut Pane| {
            let mut hit = None;
            ui.horizontal(|ui| {
                for (k, icon, tip) in [(0, ic::ARROW_UP, tr("Lên một cấp", "Up")), (1, ic::HOUSE, "Home"), (2, ic::ARROW_CLOCKWISE, tr("Tải lại", "Refresh"))] {
                    if icon_button(ui, icon, 32.0).on_hover_text(tip).clicked() {
                        hit = Some(k);
                    }
                }
                let f = field_w(ui, &mut pane.path, "/", false, ui.available_width());
                if f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    hit = Some(3);
                }
            });
            hit
        };
        let title = |ui: &mut Ui, icon: &str, t: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 40.0), Layout::right_to_left(Align::Center), |ui| {
                add(ui);
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                let f = semibold(15.0);
                ui.painter().text(r.left_center(), Align2::LEFT_CENTER, format!("{icon}  {}", fit(ui.painter(), t, &f, r.width() - 36.0)), f, pal().text);
            });
        };

        ui.painter().rect_filled(r, 0, pal().workspace);
        let foot = if job.is_some() || msg.is_some() { 52.0 } else { 0.0 };
        let mid = r.center().x;
        let lr = Rect::from_min_max(r.min, pos2(mid, r.bottom() - foot));
        let rr = Rect::from_min_max(pos2(mid, r.top()), pos2(r.right(), r.bottom() - foot));
        ui.painter().vline(mid, lr.y_range(), Stroke::new(1.0, pal().border));
        let pane = |ui: &mut Ui, r: Rect, id: &str| ui.new_child(UiBuilder::new().id_salt(id).max_rect(r.shrink2(vec2(18.0, 12.0))).layout(Layout::top_down(Align::Min)));

        // Máy bạn
        let mut c = pane(ui, lr, "sftp_left");
        let n = self.left.sel.len();
        title(&mut c, ic::DESKTOP, tr("Máy bạn", "Your computer"), &mut |ui| {
            if n > 0 && ready && has_dir && button(ui, &format!("{} ({n})  {}", tr("Tải lên", "Upload"), ic::ARROW_RIGHT), Kind::Primary).clicked() {
                up = Some(self.left.names().iter().map(|n| self.local.dir.join(n)).collect());
            }
        });
        c.add_space(8.0);
        match nav(&mut c, &mut self.left) {
            Some(0) => self.go(self.local.up()),
            Some(1) => self.go(std::env::home_dir().unwrap_or_default()),
            Some(2) => self.go(self.local.dir.clone()),
            Some(_) => {
                let t = self.left.path.trim();
                self.go(PathBuf::from(if t.ends_with(':') { format!("{t}\\") } else { t.into() }));
            }
            None => {}
        }
        c.add_space(8.0);
        if let Some(i) = self.left.list(&mut c, &self.local.items, From::Local, tr("Thư mục trống", "Empty folder"))
            && let Some(it) = self.local.items.get(i).cloned()
        {
            let p = self.local.dir.join(&it.name);
            if it.dir { self.go(p) } else if ready { up = Some(vec![p]) }
        }

        // Máy chủ
        let mut c = pane(ui, rr, "sftp_right");
        let n = self.right.sel.len();
        let mut del = false;
        title(&mut c, ic::HARD_DRIVES, &format!("{}: {host}", tr("Máy chủ", "Host")), &mut |ui| {
            if !ready {
                return;
            }
            if n > 0 && has_dir && button(ui, &format!("{}  {} ({n})", ic::ARROW_LEFT, tr("Tải xuống", "Download")), Kind::Primary).clicked() {
                down = Some(self.right.names());
            }
            if n > 0 {
                del = icon_button(ui, ic::TRASH, 34.0).on_hover_text(tr("Xoá", "Delete")).clicked();
            }
            if n == 1 && icon_button(ui, ic::PENCIL_SIMPLE, 34.0).on_hover_text(tr("Đổi tên", "Rename")).clicked() {
                let old = self.right.names().remove(0);
                (self.naming, self.focus) = (Some((Some(old.clone()), old)), true);
            }
            if icon_button(ui, ic::FOLDER_PLUS, 34.0).on_hover_text(tr("Thư mục mới", "New folder")).clicked() {
                (self.naming, self.focus) = (Some((None, String::new())), true);
            }
        });
        c.add_space(8.0);
        match nav(&mut c, &mut self.right).filter(|_| !busy) {
            Some(0) => ops.push(Op::Open(parent(&dir))),
            Some(1) => ops.push(Op::Open(String::new())),
            Some(2) => ops.push(Op::Open(dir.clone())),
            Some(_) => ops.push(Op::Open(self.right.path.trim().into())),
            None => {}
        }
        if let Some((old, name)) = &mut self.naming {
            c.add_space(8.0);
            let mut end = false;
            c.horizontal(|ui| {
                let f = field_w(ui, name, tr("Tên", "Name"), false, (ui.available_width() - 180.0).max(120.0));
                if std::mem::take(&mut self.focus) {
                    f.request_focus();
                }
                let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let go = button(ui, if old.is_some() { tr("Đổi tên", "Rename") } else { tr("Tạo", "Create") }, Kind::Primary).clicked() || enter;
                let n = name.trim().to_string();
                if go && ready && !n.is_empty() && !n.contains('/') && n != "." && n != ".." {
                    match old.clone() {
                        Some(o) if o == n => {}
                        Some(o) => ops.push(Op::Rename(dir.clone(), o, n)),
                        None => ops.push(Op::Mkdir(dir.clone(), n)),
                    }
                    end = true;
                }
                end |= button(ui, tr("Huỷ", "Cancel"), Kind::Ghost).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            });
            if end {
                self.naming = None;
            }
        }
        c.add_space(8.0);
        let empty = if busy { tr("Đang mở…", "Opening…") } else if dir.is_empty() { tr("Chưa mở được SFTP", "SFTP is not open") } else { tr("Thư mục trống", "Empty folder") };
        if let Some(it) = self.right.list(&mut c, &items, From::Host, empty).map(|i| &items[i]).filter(|_| ready) {
            if it.dir || it.link { ops.push(Op::Open(join(&dir, &it.name))) } else { down = Some(vec![it.name.clone()]) }
        }

        // Kéo giữa hai cột, hoặc từ ngoài vào
        let (pos, freed) = ui.input(|i| (i.pointer.interact_pos().unwrap_or_default(), i.pointer.any_released()));
        let (hover, drop) = ui.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| p.exists()).collect::<Vec<_>>()));
        let from = DragAndDrop::payload::<From>(ui.ctx()).map(|f| *f);
        let to = match from {
            Some(From::Local) => Some((rr, !freed)),
            Some(From::Host) => Some((lr, !freed)),
            None => hover.then_some((rr, true)),
        };
        if let Some((t, holding)) = to.filter(|t| ready && has_dir && (hover || t.0.contains(pos))) {
            if holding {
                ui.painter().rect(t.shrink(6.0), 12, pal().accent_bg.gamma_multiply(0.35), Stroke::new(2.0, pal().accent), StrokeKind::Inside);
            } else if from == Some(From::Local) {
                up = Some(self.left.names().iter().map(|n| self.local.dir.join(n)).collect());
            } else {
                down = Some(self.right.names());
            }
        }
        if let Some(f) = from.filter(|_| !freed) {
            let p = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, Id::unique("sftp_drag")));
            let g = p.layout_no_wrap(many(&if f == From::Local { self.left.names() } else { self.right.names() }), medium(13.0), pal().text);
            let b = Rect::from_min_size(pos + vec2(14.0, 10.0), g.size() + vec2(24.0, 14.0));
            p.rect(b, 8, pal().dialog, Stroke::new(1.0, pal().accent), StrokeKind::Inside);
            p.galley(b.min + vec2(12.0, 7.0), g, pal().text);
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if !drop.is_empty() {
            up = Some(drop);
        }

        let bar = Rect::from_min_max(pos2(r.left() + 18.0, r.bottom() - 48.0), r.max - vec2(18.0, 8.0));
        if foot > 0.0 {
            ui.painter().hline(r.x_range(), r.bottom() - foot, Stroke::new(1.0, pal().border));
        }
        if let Some((t, done, total)) = &job {
            let mut b = ui.new_child(UiBuilder::new().max_rect(bar).layout(Layout::right_to_left(Align::Center)));
            if button(&mut b, tr("Huỷ", "Cancel"), Kind::Ghost).clicked() {
                self.stop.store(true, Relaxed);
            }
            let k = if *total > 0 { (*done as f32 / *total as f32).min(1.0) } else { 0.0 };
            let t = if *total > 0 { format!("{t}  {} / {}", size(*done), size(*total)) } else { format!("{t}…") };
            let line = Rect::from_min_max(pos2(bar.left(), bar.bottom() - 10.0), pos2(bar.right() - 100.0, bar.bottom() - 6.0));
            ui.painter().text(pos2(bar.left(), bar.top() + 14.0), Align2::LEFT_CENTER, t, medium(13.0), pal().text);
            ui.painter().rect_filled(line, 2, pal().field);
            ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * k, line.height())), 2, pal().accent);
        } else if let Some((bad, t)) = &msg {
            let p = ui.painter();
            p.text(pos2(bar.left(), bar.center().y), Align2::LEFT_CENTER, fit(p, t, &medium(13.0), bar.width()), medium(13.0), if *bad { pal().danger } else { pal().ok });
        }

        if asking || !ready {
            (up, down) = (None, None);
        }
        if let Some(f) = up.filter(|f| !f.is_empty()) {
            let hit: Vec<String> = f.iter().filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).filter(|n| items.iter().any(|i| i.name == *n)).collect();
            let op = Op::Up(dir.clone(), f);
            if hit.is_empty() { ops.push(op) } else { ask = Some(Ask::Overwrite(op, many(&hit))) }
        }
        if let Some(n) = down.filter(|n| !n.is_empty() && has_dir) {
            ops.push(Op::Down(dir.clone(), n, self.local.dir.clone()));
        }
        if del {
            let names = self.right.names();
            let any = items.iter().find(|i| i.dir && self.right.sel.contains(&i.name)).map(|i| i.name.clone());
            ask = Some(Ask::Delete(Op::Delete(dir.clone(), names.clone()), any.clone().unwrap_or_else(|| many(&names)), any.is_some()));
        }
        ops.into_iter().for_each(|o| self.send(o));
        ask
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(safe("../../a:b"), ".._.._a_b");
        assert_eq!([safe(".."), safe("a. "), safe("nul.txt"), safe(".env")], ["_", "a", "_nul.txt", ".env"]);
        assert_eq!([parent("/a/b"), parent("/a"), parent("/")], ["/a", "/", "/"]);
        assert_eq!([join("/", "a"), join("/x", "a")], ["/a", "/x/a"]);
        assert_eq!([size(5), size(1536)], ["5 B", "1.5 KB"]);
    }

    #[test]
    fn local() {
        let root = std::env::temp_dir().join(format!("kick-local-{}", std::process::id()));
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(root.join("a.txt"), "xin").unwrap();
        let mut l = Local { dir: PathBuf::new(), items: vec![] };
        l.go(root.clone()).unwrap();
        assert_eq!(l.items.iter().map(|i| (i.name.as_str(), i.dir, i.dir || i.size == 3)).collect::<Vec<_>>(), [("b", true, true), ("a.txt", false, true)]);
        assert!(l.go("abc".into()).is_err() && l.go(root.join("không có")).is_err() && l.dir == root);
        assert_eq!(l.up(), root.parent().unwrap());
        while l.up() != l.dir && !l.dir.as_os_str().is_empty() {
            l.go(l.up()).unwrap();
        }
        assert!(!l.items.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    // Chạy với sftp-server thật của Git/OpenSSH
    #[tokio::test]
    async fn real_server() {
        let bins = ["C:/Program Files/Git/usr/lib/ssh/sftp-server.exe", "/usr/lib/openssh/sftp-server", "/usr/libexec/openssh/sftp-server"];
        let Some(bin) = bins.iter().find(|p| Path::new(p).exists()) else { return };
        let mut p = tokio::process::Command::new(bin).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let s = SftpSession::new(tokio::io::join(p.stdout.take().unwrap(), p.stdin.take().unwrap())).await.unwrap();
        let root = std::env::temp_dir().join(format!("kick-sftp-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let (src, dst, srv) = (root.join("src"), root.join("dst"), root.join("srv"));
        for d in [&src.join("sub/deep"), &dst, &srv] {
            std::fs::create_dir_all(d).unwrap();
        }
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(src.join("big.bin"), &big).unwrap();
        std::fs::write(src.join("sub/deep/tiếng việt.txt"), "xin chào").unwrap();
        std::fs::write(src.join("rỗng"), "").unwrap();
        let w = srv.to_string_lossy().replace('\\', "/");
        let w = w.split_once(':').map(|(d, r)| format!("/{}{r}", d.to_lowercase())).unwrap_or(w.clone());

        let (sh, stop, ctx) = (Mutex::new(Shared::default()), AtomicBool::new(false), Context::default());
        let io = Io { s: &s, sh: &sh, stop: &stop, ctx: &ctx };
        let names = || sh.lock().unwrap().items.iter().map(|i| i.name.clone()).collect::<Vec<_>>();
        io.exec(&Op::Up(w.clone(), vec![src.clone()])).await.unwrap();
        // tải lên lần nữa: ghi đè, không lỗi
        io.exec(&Op::Up(w.clone(), vec![src.clone()])).await.unwrap();
        assert_eq!(std::fs::read(srv.join("src/big.bin")).unwrap(), big);
        io.list(&format!("{w}/src")).await.unwrap();
        assert_eq!(names(), ["sub", "big.bin", "rỗng"]);

        io.exec(&Op::Down(w.clone(), vec!["src".into()], dst.clone())).await.unwrap();
        io.exec(&Op::Down(w.clone(), vec!["src".into()], dst.clone())).await.unwrap();
        for d in ["src", "src (1)"] {
            assert_eq!(std::fs::read(dst.join(d).join("big.bin")).unwrap(), big);
            assert_eq!(std::fs::read_to_string(dst.join(d).join("sub/deep/tiếng việt.txt")).unwrap(), "xin chào");
            assert_eq!(std::fs::read_dir(dst.join(d)).unwrap().count(), 3);
        }

        io.exec(&Op::Mkdir(w.clone(), "mới".into())).await.unwrap();
        assert!(io.exec(&Op::Rename(w.clone(), "mới".into(), "src".into())).await.is_err());
        io.exec(&Op::Rename(w.clone(), "mới".into(), "cũ".into())).await.unwrap();
        stop.store(true, Relaxed);
        assert!(io.exec(&Op::Down(w.clone(), vec!["src".into()], dst.clone())).await.is_err());
        stop.store(false, Relaxed);
        io.exec(&Op::Delete(w.clone(), vec!["src".into(), "cũ".into()])).await.unwrap();
        io.list(&w).await.unwrap();
        assert!(names().is_empty() && src.join("big.bin").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
