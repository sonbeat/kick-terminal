#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod agent;
mod caption;
mod icon;
mod term;
mod theme;
mod ui;

use eframe::egui::*;
use egui_phosphor::regular as ic;
use kick::ssh;
use kick::vault::{self, Host, Vault};
use agent::Agent;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use term::{Session, State};
use theme::*;
use ui::{Confirm, Kind, button, button_w, field, label};

const TITLE_H: f32 = 48.0;
const NAV_W: f32 = 210.0;
const PANEL_W: f32 = 380.0;

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Hosts,
    Keys,
    Ai,
    Settings,
}

#[derive(PartialEq)]
enum Stage {
    Login,
    Waiting,
    Unlock,
    Main,
}

enum Done {
    Vault(Vault, Option<&'static str>),
    Email(String),
    Answer(String),
    Agent(Id, Result<String, String>),
    Msg(&'static str),
}

enum Panel {
    Host { old: Option<String>, h: Host, port: String, auth: usize },
    NewKey(String),
    Import(String, String),
    Key(String, Option<usize>),
}

enum Act {
    DelHost(String),
    DelKey(String),
    Logout,
}

enum Ai {
    Send,
    Run,
    Skip,
    Stop,
    Close,
    Quick(usize),
}

#[derive(Clone, Copy)]
enum CardHit {
    Open,
    Edit,
    Delete,
}

struct App {
    ctx: Context,
    rt: tokio::runtime::Runtime,
    tx: Sender<Result<Done, String>>,
    rx: Receiver<Result<Done, String>>,
    busy: usize,
    stage: Stage,
    email: Option<String>,
    vault: Vault,
    page: Page,
    tabs: Vec<Session>,
    active: Option<usize>,
    next_id: u64,
    search: String,
    panel: Option<Panel>,
    key_menu: bool,
    confirm: Option<Confirm<Act>>,
    toast: Option<(String, bool, Instant)>,
    master: String,
    err: String,
    question: String,
    answer: String,
    ai_key: String,
    model: String,
    was_focused: bool,
    test_typed: bool,
    selected: Option<String>,
    page_at: Instant,
    icon: usize,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let (look, icon, lang) = theme::prefs();
        theme::set_lang(lang);
        theme::install(&cc.egui_ctx, look);
        caption::install(cc);
        let (tx, rx) = channel();
        let logged = vault::get_secret("session").is_some();
        let mut app = App {
            ctx: cc.egui_ctx.clone(),
            rt: tokio::runtime::Runtime::new().expect("tokio"),
            tx,
            rx,
            busy: 0,
            stage: if logged { Stage::Main } else { Stage::Login },
            email: vault::email(),
            vault: Vault::default(),
            page: Page::Hosts,
            tabs: vec![],
            active: None,
            next_id: 0,
            search: String::new(),
            panel: None,
            key_menu: false,
            confirm: None,
            toast: None,
            master: String::new(),
            err: String::new(),
            question: String::new(),
            answer: String::new(),
            ai_key: String::new(),
            model: String::new(),
            was_focused: true,
            test_typed: false,
            selected: None,
            page_at: Instant::now(),
            icon,
        };
        match std::env::var("KICK_TEST_DEMO").as_deref() {
            Ok(page) => app.demo(page),
            _ if app.stage == Stage::Main => app.job(|| Ok(Done::Vault(vault::load()?, None))),
            _ => {}
        }
        app
    }

    // Chụp kiểm tra UI không cần đăng nhập: KICK_TEST_DEMO=hosts|keys|panel|login|ai
    fn demo(&mut self, page: &str) {
        let host = |n: &str, u: &str| Host { name: n.into(), host: format!("{n}.kick.vn"), port: 22, user: u.into(), tmux: true, ..Default::default() };
        self.vault.hosts = vec![host("vps-sg", "root"), host("kick-link-api", "deploy"), host("litepod", "root"), host("dua", "ubuntu")];
        self.vault.keys = ["sonbeat-pc", "macbook"].iter().filter_map(|n| vault::keygen(n).ok()).collect();
        self.email = Some("demo@kick.vn".into());
        self.stage = Stage::Main;
        self.selected = Some("kick-link-api".into());
        match page {
            "keys" => self.page = Page::Keys,
            "panel" => self.open_host(self.vault.hosts.first().cloned()),
            "key" => {
                self.page = Page::Keys;
                self.panel = Some(Panel::Key("sonbeat-pc".into(), None));
            }
            "login" => self.stage = Stage::Login,
            "unlock" => self.stage = Stage::Unlock,
            "ai" => self.page = Page::Ai,
            "settings" => self.page = Page::Settings,
            "term" => {
                let spec = std::env::var("KICK_TEST_SSH").unwrap_or_default();
                let (cred, addr) = spec.rsplit_once('@').unwrap_or(("root:", &spec));
                let (user, password) = cred.split_once(':').unwrap_or((cred, ""));
                let (h, port) = addr.rsplit_once(':').map(|(h, p)| (h, p.parse().unwrap_or(22))).unwrap_or((addr, 22));
                self.vault.hosts.push(Host { name: "test".into(), host: h.into(), port, user: user.into(), password: password.into(), tmux: true, ..Default::default() });
                self.connect("test");
                if let Ok(c) = std::env::var("KICK_TEST_AI") {
                    self.tabs[0].ai = Some(Agent { note: tr("Kiểm tra hệ điều hành trước.", "Check the OS first.").into(), cmd: Some(c), ..Default::default() });
                }
            }
            _ => {}
        }
    }

    fn job(&mut self, f: impl FnOnce() -> anyhow::Result<Done> + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.busy += 1;
        std::thread::spawn(move || {
            tx.send(f().map_err(|e| format!("{e:#}"))).ok();
            ctx.request_repaint();
        });
    }

    fn edit(&mut self, msg: &'static str, f: impl FnOnce(&mut Vault) -> anyhow::Result<()> + Send + 'static) {
        self.job(move || {
            let mut v = vault::load_fresh()?;
            f(&mut v)?;
            vault::save(&v)?;
            Ok(Done::Vault(v, Some(msg)))
        });
    }

    fn toast(&mut self, s: impl Into<String>, err: bool) {
        self.toast = Some((s.into(), err, Instant::now()));
    }

    fn poll(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            self.busy = self.busy.saturating_sub(1);
            match r {
                Ok(Done::Vault(v, msg)) => {
                    self.model = v.model.clone();
                    self.vault = v;
                    if self.stage != Stage::Main {
                        self.stage = Stage::Main;
                        self.page_at = Instant::now();
                    }
                    self.master.clear();
                    self.err.clear();
                    if let Some(m) = msg {
                        self.toast(m, false);
                    }
                }
                Ok(Done::Email(e)) => {
                    self.email = Some(e);
                    self.stage = Stage::Waiting;
                    self.job(|| Ok(Done::Vault(vault::load()?, None)));
                }
                Ok(Done::Answer(a)) => self.answer = a,
                Ok(Done::Agent(id, r)) => {
                    if let Some(a) = self.tabs.iter_mut().find(|s| s.key() == id).and_then(|s| s.ai.as_mut()) {
                        a.reply(r);
                        a.focus = true;
                    }
                }
                Ok(Done::Msg(m)) => self.toast(m, false),
                Err(e) if e.contains(vault::need_master()) => self.stage = Stage::Unlock,
                Err(e) if self.stage == Stage::Unlock => self.err = e,
                Err(e) if self.stage == Stage::Waiting => {
                    self.stage = Stage::Login;
                    self.toast(e, true);
                }
                Err(e) => {
                    if e.contains("kick login") {
                        self.stage = Stage::Login;
                    }
                    self.toast(e, true);
                }
            }
        }
    }

    fn connect(&mut self, name: &str) {
        let Some(h) = self.vault.hosts.iter().find(|h| h.name == name).cloned() else { return };
        let k = match h.key.as_str() {
            "" => None,
            kn => match self.vault.keys.iter().find(|k| k.name == kn) {
                Some(k) => Some(k.clone()),
                None => return self.toast(format!("{} {kn}", tr("Không có khoá", "Missing key")), true),
            },
        };
        self.next_id += 1;
        let s = Session::open(self.rt.handle(), &self.ctx, h, k, self.next_id);
        s.focus(&self.ctx);
        self.tabs.push(s);
        self.active = Some(self.tabs.len() - 1);
    }

    fn open_host(&mut self, h: Option<Host>) {
        let old = h.as_ref().map(|h| h.name.clone());
        let h = h.unwrap_or(Host { port: 22, user: "root".into(), tmux: true, ..Default::default() });
        let auth = (!h.key.is_empty()) as usize;
        self.panel = Some(Panel::Host { old, port: h.port.to_string(), h, auth });
    }

    // "ssh user@host:port", "user@host" hoặc tên host
    fn quick(&mut self) {
        let q = self.search.trim().trim_start_matches("ssh ").trim().to_string();
        if q.is_empty() {
            return;
        }
        if self.vault.hosts.iter().any(|h| h.name == q) {
            return self.connect(&q);
        }
        let (user, rest) = q.split_once('@').unwrap_or(("root", &q));
        let (host, port) = rest.rsplit_once(':').and_then(|(h, p)| Some((h, p.parse().ok()?))).unwrap_or((rest, 22));
        if let Some(h) = self.vault.hosts.iter().find(|h| h.host == host && h.user == user && h.port == port) {
            return self.connect(&h.name.clone());
        }
        let hits = self.filtered();
        if hits.len() == 1 && !q.contains('@') {
            return self.connect(&hits[0].name.clone());
        }
        let h = Host { name: host.into(), host: host.into(), port, user: user.into(), tmux: true, ..Default::default() };
        self.panel = Some(Panel::Host { old: None, port: port.to_string(), h, auth: 0 });
    }

    fn filtered(&self) -> Vec<&Host> {
        let q = ui::fold(&self.search);
        self.vault.hosts.iter().filter(|h| q.is_empty() || [&h.name, &h.host, &h.user].iter().any(|s| ui::fold(s).contains(&q))).collect()
    }

    fn close_tab(&mut self, i: usize) {
        self.tabs.remove(i);
        self.active = match self.active {
            Some(a) if a == i => (!self.tabs.is_empty()).then(|| i.min(self.tabs.len() - 1)),
            Some(a) if a > i => Some(a - 1),
            a => a,
        };
    }

    fn run(&mut self, a: Act) {
        match a {
            Act::DelHost(n) => {
                self.panel = None;
                self.edit(tr("Đã xoá máy chủ", "Host deleted"), move |v| Ok(v.hosts.retain(|h| h.name != n)));
            }
            Act::DelKey(n) => {
                self.panel = None;
                self.edit(tr("Đã xoá khoá", "Key deleted"), move |v| Ok(v.keys.retain(|k| k.name != n)));
            }
            Act::Logout => {
                vault::logout();
                self.tabs.clear();
                self.active = None;
                self.vault = Vault::default();
                self.email = None;
                self.stage = Stage::Login;
            }
        }
    }

    // Thanh tiêu đề tự vẽ: tab + nút cửa sổ
    fn title_bar(&mut self, ui: &mut Ui, r: Rect) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let home = self.stage == Stage::Main && self.active.is_none();
        p.rect_filled(r, 0, if home { pal().workspace } else { pal().app_bg });
        let bar = ui.interact(r, Id::unique("titlebar"), Sense::click_and_drag());
        let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if bar.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
        } else if bar.drag_started_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        // Cột trái thuộc sidebar: logo, ở màn terminal thì là nút về Hosts
        let col = Rect::from_min_size(r.min, vec2(NAV_W, r.height()));
        let main = self.stage == Stage::Main;
        logo(ui, pos2(col.left() + 22.0 + 11.0 * 1320.0 / 582.0, r.center().y + 2.0), 22.0, pal().text);

        let tab_h = 32.0;
        let y = r.center().y + 2.0 - tab_h / 2.0;
        let n = self.tabs.len();
        let space = r.width() - NAV_W - 140.0 - 140.0;
        let tw = if n == 0 { 180.0 } else { (space / n as f32).clamp(90.0, 200.0) };
        let mut close = None;
        let tab = |rect: Rect, active: bool, hovered: bool| {
            let rect = rect.shrink2(vec2(0.0, 1.0));
            if active {
                p.rect(rect, 8, pal().hover, Stroke::new(1.0, pal().outline), StrokeKind::Inside);
            } else if hovered {
                p.rect_filled(rect, 8, pal().hover.gamma_multiply(0.6));
            }
        };
        if main {
            if self.active.is_some() {
                let home = Rect::from_min_size(pos2(col.right() - 98.0, y + 3.0), vec2(88.0, tab_h - 6.0));
                let hr = ui.interact(home, Id::unique("tab_home"), Sense::click());
                let t = anim(&ctx, hr.id, hr.hovered());
                p.rect_filled(home, 7, pal().hover.gamma_multiply(t));
                p.text(home.center(), Align2::CENTER_CENTER, format!("{}  {}", ic::SQUARES_FOUR, tr("Máy chủ", "Hosts")), medium(13.0), pal().text_soft.lerp_to_gamma(pal().text, t));
                if hr.clicked() {
                    self.active = None;
                    self.page_at = Instant::now();
                }
            }
            let mut x = col.right() + 6.0;
            for (i, s) in self.tabs.iter().enumerate() {
                let tr = Rect::from_min_size(pos2(x, y), vec2(tw, tab_h));
                let resp = ui.interact(tr, Id::unique(("tab", i)), Sense::click());
                let act = self.active == Some(i);
                tab(tr, act, resp.hovered());
                let dot = match s.state() {
                    State::Ready => pal().ok,
                    State::Failed(_) => pal().danger,
                    State::Closed => pal().muted,
                    _ => pal().warn,
                };
                p.circle_filled(pos2(tr.left() + 14.0, tr.center().y), 3.5, dot);
                let f = medium(13.0);
                p.text(pos2(tr.left() + 26.0, tr.center().y), Align2::LEFT_CENTER, fit(&p, &s.name, &f, tw - 56.0), f, if act { pal().text } else { pal().text_soft });
                let xr = Rect::from_center_size(pos2(tr.right() - 16.0, tr.center().y), vec2(20.0, 20.0));
                let xresp = ui.interact(xr, Id::unique(("tabx", i)), Sense::click());
                if act || resp.hovered() || xresp.hovered() {
                    if xresp.hovered() {
                        p.rect_filled(xr, 4, pal().outline);
                    }
                    p.text(xr.center(), Align2::CENTER_CENTER, ic::X, regular(12.0), pal().text_soft);
                }
                if xresp.clicked() || resp.middle_clicked() {
                    close = Some(i);
                } else if resp.clicked() {
                    self.active = Some(i);
                    s.focus(&ctx);
                }
                x = tr.right() + 2.0;
            }
            let plus = Rect::from_min_size(pos2(x + 4.0, y + 3.0), vec2(26.0, 24.0));
            if self.active.is_some() {
                let pr = ui.interact(plus, Id::unique("tab_plus"), Sense::click());
                if pr.hovered() {
                    p.rect_filled(plus, 6, pal().hover);
                }
                p.text(plus.center(), Align2::CENTER_CENTER, ic::PLUS, regular(14.0), pal().text_soft);
                if pr.clicked() {
                    self.active = None;
                    self.page = Page::Hosts;
                    self.page_at = Instant::now();
                }
            }
        }
        if let Some(a) = self.active.filter(|_| main) {
            let ar = Rect::from_min_size(pos2(r.right() - 138.0 - 76.0, y + 3.0), vec2(68.0, tab_h - 6.0));
            let resp = ui.interact(ar, Id::unique("tab_ai"), Sense::click());
            let on = self.tabs[a].ai.is_some();
            let t = anim(&ctx, resp.id, resp.hovered());
            p.rect_filled(ar, 7, pal().hover.gamma_multiply(t));
            p.text(ar.center(), Align2::CENTER_CENTER, format!("{}  AI", ic::SPARKLE), medium(13.0), if on { pal().accent_soft } else { pal().text_soft.lerp_to_gamma(pal().text, t) });
            if resp.clicked() {
                self.toggle_ai(a);
            }
        }
        if let Some(i) = close {
            self.close_tab(i);
        }

        let mut bx = r.right() - 46.0;
        for (k, icon) in [ic::X, if maxed { ic::COPY_SIMPLE } else { ic::SQUARE }, ic::MINUS].into_iter().enumerate() {
            let br = Rect::from_min_size(pos2(bx, r.top()), vec2(46.0, r.height()));
            let resp = ui.interact(br, Id::unique(("win", k)), Sense::click());
            let hov = resp.hovered() || k == 1 && caption::hovered();
            if hov {
                p.rect_filled(br, 0, if k == 0 { pal().danger } else { pal().hover });
            }
            p.text(br.center(), Align2::CENTER_CENTER, icon, regular(14.0), if hov { pal().text } else { pal().text_soft });
            if resp.clicked() {
                ctx.send_viewport_cmd(match k {
                    0 => ViewportCommand::Close,
                    1 => ViewportCommand::Maximized(!maxed),
                    _ => ViewportCommand::Minimized(true),
                });
            }
            bx -= 46.0;
        }
    }

    fn login(&mut self, ui: &mut Ui, r: Rect) {
        let card = Rect::from_center_size(r.center() - vec2(0.0, 30.0), vec2(360.0, 380.0));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(card).layout(Layout::top_down(Align::Center)));
        let (lr, _) = ui.allocate_exact_size(vec2(160.0, 52.0), Sense::hover());
        logo(&ui, lr.center(), 52.0, pal().text);
        ui.add_space(40.0);
        match self.stage {
            Stage::Login => {
                if ui::google_button(&mut ui, 360.0).clicked() {
                    self.stage = Stage::Waiting;
                    self.job(|| Ok(Done::Email(vault::login()?)));
                }
            }
            Stage::Waiting => {
                ui.horizontal(|ui| {
                    ui.add_space(86.0);
                    ui.spinner();
                    ui.label(RichText::new(if self.email.is_some() { tr("Đang mở vault…", "Opening vault…") } else { tr("Đang chờ trình duyệt…", "Waiting for browser…") }).color(pal().text_soft));
                });
                ui.add_space(16.0);
                if button_w(&mut ui, tr("Huỷ", "Cancel"), Kind::Ghost, 360.0).clicked() {
                    self.stage = Stage::Login;
                }
            }
            _ => {
                ui.label(RichText::new(self.email.clone().unwrap_or_default()).color(pal().text_soft));
                ui.add_space(6.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    label(ui, tr("Vault cũ: nhập master password một lần", "Old vault: enter the master password once"));
                    let f = field(ui, &mut self.master, "", true);
                    if !self.err.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new(&self.err).color(pal().danger));
                    }
                    ui.add_space(16.0);
                    let go = button_w(ui, if self.busy > 0 { tr("Đang mở…", "Opening…") } else { tr("Mở khoá", "Unlock") }, Kind::Primary, 360.0).clicked() || f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if go && self.busy == 0 && !self.master.is_empty() {
                        self.err.clear();
                        let m = self.master.clone();
                        self.job(move || {
                            vault::set_secret("master", &m)?;
                            Ok(Done::Vault(vault::load_fresh()?, Some(tr("Đã chuyển vault sang khoá tài khoản Google", "Vault now uses your Google account key"))))
                        });
                    }
                    ui.add_space(8.0);
                    if button_w(ui, tr("Đổi tài khoản", "Switch account"), Kind::Ghost, 360.0).clicked() {
                        self.run(Act::Logout);
                    }
                });
            }
        }
    }

    fn nav(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, pal().workspace);
        let items = [(Page::Hosts, ic::HARD_DRIVES, tr("Máy chủ", "Hosts")), (Page::Keys, ic::KEY, tr("Khoá SSH", "Keychain")), (Page::Ai, ic::SPARKLE, "AI"), (Page::Settings, ic::GEAR_SIX, tr("Cài đặt", "Settings"))];
        let row = |k: f32| Rect::from_min_size(pos2(r.left() + 10.0, r.top() + 24.0 + k * 44.0), vec2(r.width() - 20.0, 40.0));
        let cur = items.iter().position(|x| x.0 == self.page).unwrap_or(0);
        let y = glide(ui.ctx(), Id::unique("nav_y"), cur as f32);
        let hover_at = ui.input(|i| i.pointer.hover_pos()).and_then(|h| (0..items.len()).find(|&k| k != cur && row(k as f32).contains(h)));
        for k in 0..items.len() {
            let t = anim(ui.ctx(), Id::unique(("nav_h", k)), hover_at == Some(k));
            p.rect_filled(row(k as f32), 8, pal().hover.gamma_multiply(t));
        }
        p.rect_filled(row(y), 8, pal().accent_bg);
        for (k, (page, icon, name)) in items.into_iter().enumerate() {
            let ir = row(k as f32);
            let resp = ui.interact(ir, Id::unique(("nav", k)), Sense::click());
            let on = self.page == page;
            p.text(pos2(ir.left() + 14.0, ir.center().y), Align2::LEFT_CENTER, icon, filled(17.0), if on { pal().accent_soft } else { pal().text_soft });
            p.text(pos2(ir.left() + 42.0, ir.center().y), Align2::LEFT_CENTER, name, medium(14.0), if on { pal().text } else { pal().text_soft });
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() && !on {
                self.page = page;
                self.panel = None;
                self.page_at = Instant::now();
            }
        }
        if self.busy > 0 {
            let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(r.left() + 20.0, r.bottom() - 40.0), vec2(30.0, 30.0))));
            c.spinner();
        }
    }

    fn cards(&mut self, ui: &mut Ui, items: Vec<(String, String, &'static str, bool)>, connect: bool, mut on: impl FnMut(&mut Self, usize, CardHit)) {
        let (gap, h) = (14.0, 76.0);
        let w = ui.available_width();
        let n = (((w + gap) / (280.0 + gap)) as usize).max(1);
        let cw = (w - gap * (n - 1) as f32) / n as f32;
        let rows = items.len().div_ceil(n);
        let (area, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (h + gap) + 4.0), Sense::hover());
        let ctx = ui.ctx().clone();
        for (i, (name, sub, icon, live)) in items.iter().enumerate() {
            let base = Rect::from_min_size(area.min + vec2((i % n) as f32 * (cw + gap), 4.0 + (i / n) as f32 * (h + gap)), vec2(cw, h));
            let id = ui.scope_id().with(("card", name));
            let resp = ui.interact(base, id, Sense::click());
            let sel = connect && self.selected.as_deref() == Some(name.as_str());
            let t = anim(&ctx, id.with("hot"), resp.contains_pointer());
            let s = anim(&ctx, id.with("sel"), sel);
            let cr = base;
            let p = ui.painter();
            let fill = pal().surface;
            p.rect(cr, 14, fill, Stroke::new(1.0, pal().border.lerp_to_gamma(pal().accent, t.max(s))), StrokeKind::Inside);
            let tile = Rect::from_min_size(cr.min + vec2(16.0, 16.0), vec2(44.0, 44.0));
            p.rect_filled(tile, 12, pal().accent_bg);
            p.text(tile.center(), Align2::CENTER_CENTER, *icon, regular(22.0), pal().accent_soft);
            if *live {
                p.circle(tile.right_bottom() - vec2(3.0, 3.0), 5.5, pal().ok, Stroke::new(2.5, fill));
            }
            let tx = tile.right() + 14.0;
            let tw = cr.right() - tx - 16.0;
            let f = semibold(15.0);
            p.text(pos2(tx, cr.top() + 28.0), Align2::LEFT_CENTER, fit(p, name, &f, tw), f, pal().text);
            p.text(pos2(tx, cr.top() + 49.0), Align2::LEFT_CENTER, fit(p, sub, &regular(12.5), tw), regular(12.5), pal().muted);

            // Nút hiện khi rê chuột hoặc đang chọn, che chữ bằng dải mờ
            let k = if connect { t.max(s) } else { t };
            let cb = Rect::from_min_size(pos2(cr.right() - 90.0, cr.center().y - 16.0), vec2(76.0, 32.0));
            let er = Rect::from_center_size(pos2(if connect { cb.left() - 22.0 } else { cr.right() - 30.0 }, cr.center().y), vec2(32.0, 32.0));
            let mut hit = None;
            if k > 0.01 {
                let left = er.left() - 8.0;
                let c = fill.gamma_multiply(k);
                let g = Rect::from_min_max(pos2(left - 28.0, cr.top() + 1.0), pos2(left, cr.bottom() - 1.0));
                let mut m = Mesh::default();
                for (pt, col) in [(g.left_top(), Color32::TRANSPARENT), (g.right_top(), c), (g.right_bottom(), c), (g.left_bottom(), Color32::TRANSPARENT)] {
                    m.colored_vertex(pt, col);
                }
                m.add_triangle(0, 1, 2);
                m.add_triangle(0, 2, 3);
                p.add(m);
                p.rect_filled(Rect::from_min_max(pos2(left, cr.top() + 1.0), cr.right_bottom() - vec2(1.0, 1.0)), CornerRadius { ne: 13, se: 13, ..Default::default() }, c);
                let eresp = ui.interact(er, id.with("edit"), Sense::click());
                let eh = anim(&ctx, eresp.id, eresp.hovered());
                p.rect_filled(er, 8, pal().outline.gamma_multiply(eh * k));
                p.text(er.center(), Align2::CENTER_CENTER, ic::PENCIL_SIMPLE, regular(16.0), pal().text_soft.gamma_multiply(k));
                if eresp.clicked() {
                    hit = Some(CardHit::Edit);
                }
                if connect {
                    let cresp = ui.interact(cb, id.with("go"), Sense::click());
                    let ch = anim(&ctx, cresp.id, cresp.hovered());
                    p.rect(cb, 8, pal().field.lerp_to_gamma(pal().outline, ch).gamma_multiply(k), Stroke::new(1.0, pal().outline.gamma_multiply(k)), StrokeKind::Inside);
                    p.text(cb.center(), Align2::CENTER_CENTER, tr("Kết nối", "Connect"), medium(13.0), pal().text.gamma_multiply(k));
                    if cresp.clicked() {
                        hit = Some(CardHit::Open);
                    }
                }
            }
            if resp.contains_pointer() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            if hit.is_none() && resp.double_clicked() && connect {
                hit = Some(CardHit::Open);
            } else if hit.is_none() && resp.clicked() {
                if connect {
                    self.selected = Some(name.clone());
                } else {
                    hit = Some(CardHit::Open);
                }
            }
            if let Some(hh) = hit {
                on(self, i, hh);
            }
            resp.context_menu(|ui| {
                for (label, hit) in [(if connect { tr("Kết nối", "Connect") } else { tr("Mở", "Open") }, CardHit::Open), (tr("Sửa", "Edit"), CardHit::Edit), (tr("Xoá", "Delete"), CardHit::Delete)] {
                    if ui.button(label).clicked() {
                        on(self, i, hit);
                        ui.close();
                    }
                }
            });
        }
    }

    fn hosts(&mut self, ui: &mut Ui) {
        {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            let r = Rect::from_min_max(row.min, pos2(row.right() - 108.0, row.bottom()));
            ui.painter().rect(r, 10, pal().field, Stroke::new(1.0, pal().field_border), StrokeKind::Inside);
            ui.painter().text(pos2(r.left() + 16.0, r.center().y), Align2::LEFT_CENTER, ic::MAGNIFYING_GLASS, regular(17.0), pal().muted);
            let te = TextEdit::singleline(&mut self.search).hint_text(RichText::new(tr("Tìm máy chủ hoặc ssh user@host…", "Search hosts or ssh user@host…")).color(pal().muted)).frame(Frame::NONE).font(regular(15.0)).align(Align2::LEFT_CENTER);
            let resp = ui.put(Rect::from_min_max(r.min + vec2(42.0, 0.0), r.max - vec2(12.0, 0.0)), te);
            let br = Rect::from_min_max(pos2(row.right() - 100.0, row.top()), row.max);
            let b = ui.interact(br, Id::unique("quick_connect"), Sense::click());
            ui.painter().rect_filled(br, 10, if b.hovered() { pal().accent_hover } else { pal().accent });
            ui.painter().text(br.center(), Align2::CENTER_CENTER, tr("Kết nối", "Connect"), regular(14.0), pal().on_accent);
            if b.clicked() || resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                self.quick();
            }
        }
        ui.add_space(16.0);
        if button(ui, &format!("{}  {}", ic::PLUS, tr("Thêm máy chủ", "New host")), Kind::Ghost).clicked() {
            self.open_host(None);
        }
        ui.add_space(22.0);
        ui.label(RichText::new(tr("Máy chủ", "Hosts")).font(semibold(15.0)));
        ui.add_space(10.0);
        let live = |n: &str| self.tabs.iter().any(|s| s.name == n && s.state() == State::Ready);
        let items: Vec<_> = self.filtered().iter().map(|h| (h.name.clone(), format!("{}@{}{}", h.user, h.host, if h.port == 22 { String::new() } else { format!(":{}", h.port) }), ic::HARD_DRIVES, live(&h.name))).collect();
        if items.is_empty() {
            ui.label(RichText::new(if self.vault.hosts.is_empty() { tr("Chưa có máy chủ", "No hosts yet") } else { tr("Không tìm thấy", "No results") }).color(pal().muted));
            return;
        }
        let names: Vec<String> = items.iter().map(|x| x.0.clone()).collect();
        if let Some(sel) = self.selected.clone().filter(|s| names.contains(s))
            && self.panel.is_none()
            && self.confirm.is_none()
            && ui.memory(|m| m.focused().is_none())
            && ui.input(|i| i.key_pressed(Key::Enter))
        {
            return self.connect(&sel);
        }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.cards(ui, items, true, |app, i, hit| {
                let name = names[i].clone();
                match hit {
                    CardHit::Open => app.connect(&name),
                    CardHit::Edit => app.open_host(app.vault.hosts.iter().find(|h| h.name == name).cloned()),
                    CardHit::Delete => app.confirm = Some(del_host(name)),
                }
            })
        });
    }

    fn keys(&mut self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(150.0, 40.0), Sense::hover());
        let main = Rect::from_min_size(r.min, vec2(116.0, 40.0));
        let caret = Rect::from_min_max(pos2(main.right(), r.top()), r.max);
        let (m, c) = (ui.interact(main, Id::unique("newkey"), Sense::click()), ui.interact(caret, Id::unique("newkey_caret"), Sense::click()));
        let p = ui.painter();
        p.rect(r, 8, Color32::TRANSPARENT, Stroke::new(1.0, pal().outline), StrokeKind::Inside);
        for (rr, h) in [(main, m.hovered()), (caret, c.hovered())] {
            if h {
                p.rect_filled(rr.shrink(1.0), 7, pal().hover);
            }
        }
        p.vline(main.right(), r.y_range().shrink(6.0), Stroke::new(1.0, pal().outline));
        p.text(main.center(), Align2::CENTER_CENTER, format!("{}  {}", ic::PLUS, tr("Tạo khoá", "New key")), semibold(13.5), pal().text);
        p.text(caret.center(), Align2::CENTER_CENTER, ic::CARET_DOWN, regular(13.0), pal().text_soft);
        if m.clicked() {
            self.panel = Some(Panel::NewKey(String::new()));
        }
        if c.clicked() {
            self.key_menu = !self.key_menu;
        }
        if self.key_menu {
            let mr = Rect::from_min_size(pos2(r.left(), r.bottom() + 4.0), vec2(200.0, 80.0));
            Area::new(Id::unique("keymenu")).order(Order::Foreground).fixed_pos(mr.min).show(ui.ctx(), |ui| {
                ui.painter().rect(mr, 8, pal().surface, Stroke::new(1.0, pal().outline), StrokeKind::Inside);
                for (k, (icon, name)) in [(ic::KEY, tr("Tạo khoá ED25519", "Generate ED25519 key")), (ic::FILE_ARROW_UP, tr("Nhập khoá có sẵn", "Import existing key"))].into_iter().enumerate() {
                    let ir = Rect::from_min_size(mr.min + vec2(4.0, 4.0 + k as f32 * 36.0), vec2(192.0, 36.0));
                    let resp = ui.interact(ir, Id::unique(("keymenu", k)), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(ir, 6, pal().hover);
                    }
                    ui.painter().text(pos2(ir.left() + 12.0, ir.center().y), Align2::LEFT_CENTER, format!("{icon}  {name}"), regular(14.0), pal().text);
                    if resp.clicked() {
                        self.panel = Some(if k == 0 { Panel::NewKey(String::new()) } else { Panel::Import(String::new(), String::new()) });
                        self.key_menu = false;
                    }
                }
            });
            if ui.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|a| !mr.contains(a) && !caret.contains(a))) {
                self.key_menu = false;
            }
        }
        ui.add_space(22.0);
        ui.label(RichText::new(tr("Khoá SSH", "Keys")).font(semibold(15.0)));
        ui.add_space(10.0);
        if self.vault.keys.is_empty() {
            ui.label(RichText::new(tr("Chưa có khoá", "No keys yet")).color(pal().muted));
            return;
        }
        let used = |n: &str| self.vault.hosts.iter().filter(|h| h.key == n).count();
        let items: Vec<_> = self.vault.keys.iter().map(|k| (k.name.clone(), format!("{} · {} {}", kind(&k.public_key), used(&k.name), tr("máy chủ", "hosts")), ic::KEY, false)).collect();
        let names: Vec<String> = items.iter().map(|x| x.0.clone()).collect();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.cards(ui, items, false, |app, i, hit| {
                let name = names[i].clone();
                match hit {
                    CardHit::Delete => app.confirm = Some(del_key(&name)),
                    _ => app.panel = Some(Panel::Key(name, None)),
                }
            })
        });
    }

    fn ai(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("AI").font(semibold(20.0)));
        ui.add_space(14.0);
        if self.vault.openrouter_key.is_empty() {
            ui.label(RichText::new(tr("Chưa có OpenRouter key", "No OpenRouter key")).color(pal().muted));
            ui.add_space(10.0);
            if button(ui, tr("Mở Cài đặt", "Open Settings"), Kind::Ghost).clicked() {
                self.page = Page::Settings;
            }
            return;
        }
        let resp = ui::area(ui, &mut self.question, tr("Hỏi lệnh Linux, lỗi VPS…  (Ctrl+Enter để gửi)", "Ask about Linux commands, VPS errors…  (Ctrl+Enter to send)"), 4, false);
        ui.add_space(12.0);
        let send = resp.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
        ui.horizontal(|ui| {
            if (button(ui, if self.busy > 0 { tr("Đang hỏi…", "Asking…") } else { tr("Hỏi", "Ask") }, Kind::Primary).clicked() || send) && self.busy == 0 && !self.question.trim().is_empty() {
                let (v, q) = (self.vault.clone(), self.question.clone());
                self.answer.clear();
                self.job(move || Ok(Done::Answer(vault::ask(&v, &q)?)));
            }
            let model = if self.vault.model.is_empty() { vault::DEFAULT_MODEL } else { &self.vault.model };
            ui.label(RichText::new(model).color(pal().muted).font(regular(12.5)));
        });
        if !self.answer.is_empty() {
            ui.add_space(16.0);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().fill(pal().surface).stroke(Stroke::new(1.0, pal().border)).corner_radius(12).inner_margin(16).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(&self.answer).font(regular(14.5))).selectable(true));
                });
            });
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let w = ui.available_width().min(580.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - w) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.label(RichText::new(tr("Tài khoản", "Account")).font(semibold(16.0)));
                    ui.add_space(8.0);
                    ui.allocate_ui_with_layout(vec2(w, 40.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new(self.email.clone().unwrap_or_default()).color(pal().text_soft));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, &format!("{}  {}", ic::SIGN_OUT, tr("Đăng xuất", "Sign out")), Kind::Ghost).clicked() {
                                let mut c = Confirm::new(tr("Đăng xuất?", "Sign out?"), tr("Máy này quên vault. Vault trên đám mây vẫn còn.", "This device forgets the vault. The cloud vault stays."), tr("Đăng xuất", "Sign out"), Act::Logout);
                                c.danger = false;
                                self.confirm = Some(c);
                            }
                        });
                    });
                    ui.add_space(28.0);
                    ui.label(RichText::new(tr("Giao diện", "Appearance")).font(semibold(16.0)));
                    ui.add_space(12.0);
                    self.themes(ui);
                    ui.add_space(20.0);
                    ui.label(RichText::new(tr("Biểu tượng", "App icon")).font(semibold(16.0)));
                    ui.add_space(12.0);
                    self.icons(ui);
                    ui.add_space(20.0);
                    ui.label(RichText::new(tr("Ngôn ngữ", "Language")).font(semibold(16.0)));
                    ui.add_space(12.0);
                    let mut l = theme::lang();
                    if ui.allocate_ui(vec2(320.0, 40.0), |ui| ui::pills(ui, &["Tiếng Việt", "English"], &mut l)).inner {
                        theme::set_lang(l);
                        theme::save_prefs(self.icon);
                    }
                    ui.add_space(28.0);
                    ui.label(RichText::new("OpenRouter").font(semibold(16.0)));
                    label(ui, "API key");
                    field(ui, &mut self.ai_key, if self.vault.openrouter_key.is_empty() { "sk-or-…" } else { tr("Đã lưu · nhập để đổi", "Saved · type to change") }, true);
                    label(ui, "Model");
                    field(ui, &mut self.model, vault::DEFAULT_MODEL, false);
                    ui.add_space(16.0);
                    if button(ui, tr("Lưu", "Save"), Kind::Primary).clicked() {
                        let (key, model) = (std::mem::take(&mut self.ai_key), self.model.trim().to_string());
                        self.edit(tr("Đã lưu", "Saved"), move |v| {
                            if !key.trim().is_empty() {
                                v.openrouter_key = key.trim().into();
                            }
                            v.model = model;
                            Ok(())
                        });
                    }
                    ui.add_space(24.0);
                });
            });
        });
    }

    fn themes(&mut self, ui: &mut Ui) {
        let (gap, cw, ch) = (12.0, 132.0, 96.0);
        let w = ui.available_width();
        let n = (((w + gap) / (cw + gap)) as usize).max(1);
        let (area, _) = ui.allocate_exact_size(vec2(w, PALS.len().div_ceil(n) as f32 * (ch + gap)), Sense::hover());
        for (i, t) in PALS.iter().enumerate() {
            let r = Rect::from_min_size(area.min + vec2((i % n) as f32 * (cw + gap), (i / n) as f32 * (ch + gap)), vec2(cw, ch));
            let resp = ui.interact(r, Id::unique(("theme", i)), Sense::click());
            let on = theme::theme() == i;
            let hv = anim(ui.ctx(), resp.id, resp.hovered());
            let p = ui.painter();
            p.rect(r, 12, pal().surface.lerp_to_gamma(pal().hover, hv), Stroke::new(if on { 2.0 } else { 1.0 }, if on { pal().accent } else { pal().border.lerp_to_gamma(pal().outline, hv) }), StrokeKind::Inside);
            let pv = Rect::from_min_size(r.min, vec2(cw, 64.0)).shrink(8.0);
            p.rect(pv, 8, t.app_bg, Stroke::new(1.0, t.border), StrokeKind::Inside);
            p.rect_filled(Rect::from_min_size(pv.min + vec2(5.0, 5.0), vec2(28.0, pv.height() - 10.0)), 4, t.surface);
            p.rect_filled(Rect::from_min_size(pv.min + vec2(40.0, 9.0), vec2(pv.width() - 50.0, 5.0)), 3, t.muted.gamma_multiply(0.6));
            p.rect_filled(Rect::from_min_size(pv.min + vec2(40.0, 19.0), vec2(pv.width() - 70.0, 5.0)), 3, t.muted.gamma_multiply(0.35));
            p.rect_filled(Rect::from_min_size(pos2(pv.left() + 40.0, pv.bottom() - 16.0), vec2(34.0, 11.0)), 6, t.accent);
            p.text(pos2(r.left() + 12.0, r.bottom() - 17.0), Align2::LEFT_CENTER, tr(t.name, t.en), medium(13.0), pal().text);
            if on {
                let c = pos2(r.right() - 17.0, r.bottom() - 17.0);
                p.circle_filled(c, 8.0, pal().accent);
                p.text(c, Align2::CENTER_CENTER, ic::CHECK, regular(11.0), pal().on_accent);
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() && !on {
                theme::set_theme(&self.ctx, i);
                theme::save_prefs(self.icon);
            }
        }
    }

    fn icons(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
            ui.painter().rect(r, 18, Color32::BLACK, Stroke::new(1.0, pal().border), StrokeKind::Inside);
            logo(ui, r.center(), 22.0, hex(ICON_COLORS[self.icon]));
            ui.add_space(20.0);
            for (i, &rgb) in ICON_COLORS.iter().enumerate() {
                let (sr, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
                let on = self.icon == i;
                let hv = anim(ui.ctx(), resp.id, resp.hovered() || on);
                let p = ui.painter();
                p.circle_stroke(sr.center(), 17.0, Stroke::new(2.0, (if on { pal().text } else { pal().outline }).gamma_multiply(hv)));
                p.circle(sr.center(), 12.0, hex(rgb), Stroke::new(1.0, Color32::from_white_alpha(30)));
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() && !on {
                    self.icon = i;
                    theme::save_prefs(i);
                    let ctx = self.ctx.clone();
                    self.job(move || {
                        ctx.send_viewport_cmd(ViewportCommand::Icon(Some(Arc::new(icon::window(rgb)))));
                        icon::apply(rgb)?;
                        Ok(Done::Msg(tr("Đã đổi biểu tượng", "Icon changed")))
                    });
                }
                ui.add_space(2.0);
            }
        });
    }

    fn side_panel(&mut self, ui: &mut Ui, r: Rect, t: f32) {
        let r = r.translate(vec2(36.0 * (1.0 - t), 0.0));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(r));
        ui.multiply_opacity(t);
        ui.painter().add(epaint::Shadow { offset: [-6, 0], blur: 24, spread: 0, color: Color32::from_black_alpha(90) }.as_shape(r, 0));
        ui.painter().rect_filled(r, 0, pal().surface);
        ui.painter().vline(r.left() + 0.5, r.y_range(), Stroke::new(1.0, pal().border));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(24.0, 20.0))).layout(Layout::top_down(Align::Min)));
        let title = match &self.panel {
            Some(Panel::Host { old: Some(_), .. }) => tr("Sửa máy chủ", "Edit host").to_string(),
            Some(Panel::Host { .. }) => tr("Thêm máy chủ", "New host").into(),
            Some(Panel::NewKey(_)) => tr("Tạo khoá", "New key").into(),
            Some(Panel::Import(..)) => tr("Nhập khoá", "Import key").into(),
            Some(Panel::Key(n, _)) => n.clone(),
            None => return,
        };
        let mut closed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).font(semibold(18.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| closed = ui::icon_button(ui, ic::X, 30.0).clicked());
        });
        if closed || ui.input(|i| i.key_pressed(Key::Escape)) && self.confirm.is_none() {
            self.panel = None;
            return;
        }
        ui.add_space(6.0);
        let keys: Vec<String> = self.vault.keys.iter().map(|k| k.name.clone()).collect();
        let hosts: Vec<String> = self.vault.hosts.iter().map(|h| h.name.clone()).collect();
        let mut act: Option<Box<dyn FnOnce(&mut App)>> = None;
        match self.panel.as_mut().unwrap() {
            Panel::Host { old, h, port, auth } => {
                label(&mut ui, tr("Tên", "Name"));
                field(&mut ui, &mut h.name, tr("vd: vps-sg", "e.g. vps-sg"), false);
                label(&mut ui, tr("Địa chỉ", "Address"));
                field(&mut ui, &mut h.host, tr("IP hoặc domain", "IP or domain"), false);
                ui.columns(2, |c| {
                    label(&mut c[0], tr("Cổng", "Port"));
                    field(&mut c[0], port, "22", false);
                    label(&mut c[1], tr("Người dùng", "User"));
                    field(&mut c[1], &mut h.user, "root", false);
                });
                label(&mut ui, tr("Đăng nhập bằng", "Sign in with"));
                ui::pills(&mut ui, &[tr("Mật khẩu", "Password"), tr("Khoá SSH", "SSH key")], auth);
                if *auth == 0 {
                    label(&mut ui, tr("Mật khẩu", "Password"));
                    field(&mut ui, &mut h.password, "", true);
                } else {
                    label(&mut ui, tr("Khoá", "Key"));
                    let sel = keys.iter().position(|k| *k == h.key);
                    if let Some(i) = ui::select(&mut ui, Id::unique("hostkey"), &keys, sel, if keys.is_empty() { tr("Chưa có khoá", "No keys yet") } else { tr("Chọn khoá", "Choose key") }) {
                        h.key = keys[i].clone();
                    }
                }
                ui.add_space(14.0);
                ui::check(&mut ui, &mut h.tmux, tr("Giữ phiên khi thoát (tmux)", "Keep session on exit (tmux)"));
                ui.add_space(22.0);
                ui.horizontal(|ui| {
                    if button(ui, tr("Lưu", "Save"), Kind::Primary).clicked() {
                        let mut h = h.clone();
                        let old = old.clone();
                        h.name = h.name.trim().into();
                        h.host = h.host.trim().into();
                        act = Some(match port.trim().parse::<u16>() {
                            _ if h.name.is_empty() || h.host.is_empty() => Box::new(|a| a.toast(tr("Thiếu tên hoặc địa chỉ", "Name or address missing"), true)),
                            Err(_) => Box::new(|a| a.toast(tr("Port sai", "Invalid port"), true)),
                            _ if *auth == 1 && h.key.is_empty() => Box::new(|a| a.toast(tr("Chưa chọn khoá", "No key selected"), true)),
                            Ok(p) => {
                                h.port = p;
                                if *auth == 0 {
                                    h.key.clear()
                                } else {
                                    h.password.clear()
                                }
                                Box::new(move |a| {
                                    a.panel = None;
                                    a.edit(tr("Đã lưu máy chủ", "Host saved"), move |v| {
                                        match v.hosts.iter().position(|x| Some(&x.name) == old.as_ref() || x.name == h.name) {
                                            Some(i) => v.hosts[i] = h,
                                            None => v.hosts.push(h),
                                        }
                                        Ok(())
                                    })
                                })
                            }
                        });
                    }
                    if let Some(o) = old.clone() {
                        if button(ui, tr("Kết nối", "Connect"), Kind::Ghost).clicked() {
                            let o = o.clone();
                            act = Some(Box::new(move |a| a.connect(&o)));
                        }
                        if button(ui, tr("Xoá", "Delete"), Kind::Ghost).clicked() {
                            act = Some(Box::new(move |a| a.confirm = Some(del_host(o))));
                        }
                    }
                });
            }
            Panel::NewKey(name) => {
                label(&mut ui, tr("Tên khoá", "Key name"));
                let f = field(&mut ui, name, tr("vd: laptop", "e.g. laptop"), false);
                ui.add_space(18.0);
                if (button(&mut ui, tr("Tạo khoá ED25519", "Generate ED25519 key"), Kind::Primary).clicked() || f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) && !name.trim().is_empty() {
                    let n = name.trim().to_string();
                    act = Some(Box::new(move |a| {
                        a.panel = Some(Panel::Key(n.clone(), None));
                        a.edit(tr("Đã tạo khoá", "Key created"), move |v| {
                            let k = vault::keygen(&n)?;
                            v.keys.retain(|x| x.name != k.name);
                            v.keys.push(k);
                            Ok(())
                        })
                    }));
                }
            }
            Panel::Import(name, pem) => {
                label(&mut ui, tr("Tên khoá", "Key name"));
                field(&mut ui, name, tr("vd: id_ed25519", "e.g. id_ed25519"), false);
                label(&mut ui, tr("Khoá riêng", "Private key"));
                let (dr, dresp) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::click());
                let hover = dresp.hovered() || ui.input(|i| !i.raw.hovered_files.is_empty());
                ui.painter().rect(dr, 10, if hover { pal().accent_bg } else { pal().field }, Stroke::new(1.0, if hover { pal().accent } else { pal().field_border }), StrokeKind::Inside);
                ui.painter().text(dr.center(), Align2::CENTER_CENTER, format!("{}  {}", ic::FILE_ARROW_UP, tr("Kéo file khoá vào đây hoặc bấm để chọn", "Drop a key file here or click to choose")), regular(13.5), pal().text_soft);
                let mut path = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()).filter(|p| p.is_file()));
                if dresp.clicked() {
                    path = rfd::FileDialog::new().set_directory(std::env::home_dir().unwrap_or_default().join(".ssh")).pick_file();
                }
                if let Some(pth) = path {
                    *pem = std::fs::read_to_string(&pth).unwrap_or_default();
                    if name.is_empty() {
                        *name = pth.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    }
                }
                ui.add_space(8.0);
                ui::area(&mut ui, pem, "-----BEGIN OPENSSH PRIVATE KEY-----", 6, true);
                ui.add_space(18.0);
                if button(&mut ui, tr("Nhập", "Import"), Kind::Primary).clicked() && !name.trim().is_empty() && !pem.trim().is_empty() {
                    let (n, p) = (name.trim().to_string(), pem.clone());
                    act = Some(Box::new(move |a| {
                        a.panel = Some(Panel::Key(n.clone(), None));
                        a.edit(tr("Đã nhập khoá", "Key imported"), move |v| {
                            let k = vault::import_key(&n, &p)?;
                            v.keys.retain(|x| x.name != k.name);
                            v.keys.push(k);
                            Ok(())
                        })
                    }));
                }
            }
            Panel::Key(name, target) => {
                let Some(k) = self.vault.keys.iter().find(|k| k.name == *name) else {
                    ui.spinner();
                    return;
                };
                label(&mut ui, tr("Loại", "Type"));
                ui.label(kind(&k.public_key));
                label(&mut ui, tr("Khoá công khai", "Public key"));
                Frame::new().fill(pal().field).stroke(Stroke::new(1.0, pal().field_border)).corner_radius(8).inner_margin(12).show(&mut ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(&k.public_key).font(FontId::monospace(12.0)).color(pal().text_soft)).selectable(true).wrap());
                });
                ui.add_space(10.0);
                if button(&mut ui, &format!("{}  {}", ic::COPY, tr("Sao chép khoá công khai", "Copy public key")), Kind::Ghost).clicked() {
                    let pk = k.public_key.clone();
                    act = Some(Box::new(move |a| {
                        a.ctx.copy_text(pk);
                        a.toast(tr("Đã sao chép", "Copied"), false);
                    }));
                }
                label(&mut ui, tr("Cài lên máy chủ", "Install on VPS"));
                if let Some(i) = ui::select(&mut ui, Id::unique("pushhost"), &hosts, *target, if hosts.is_empty() { tr("Chưa có máy chủ", "No hosts yet") } else { tr("Chọn máy chủ", "Choose host") }) {
                    *target = Some(i);
                }
                ui.add_space(10.0);
                let (kn, tg) = (name.clone(), target.and_then(|i| hosts.get(i).cloned()));
                ui.horizontal(|ui| {
                    if button(ui, tr("Cài khoá", "Install key"), Kind::Primary).clicked() {
                        act = Some(Box::new(move |a| match tg {
                            Some(t) => a.push_key(kn, t),
                            None => a.toast(tr("Chưa chọn máy chủ", "No host selected"), true),
                        }));
                    }
                    let n = name.clone();
                    if button(ui, tr("Xoá khoá", "Delete key"), Kind::Ghost).clicked() {
                        act = Some(Box::new(move |a| a.confirm = Some(del_key(&n))));
                    }
                });
            }
        }
        if let Some(f) = act {
            f(self);
        }
    }

    fn push_key(&mut self, key: String, host: String) {
        let Some(h) = self.vault.hosts.iter().find(|h| h.name == host).cloned() else { return };
        let auth = self.vault.keys.iter().find(|k| !h.key.is_empty() && k.name == h.key).cloned();
        let Some(public) = self.vault.keys.iter().find(|k| k.name == key).map(|k| k.public_key.clone()) else { return };
        let rt = self.rt.handle().clone();
        self.toast(format!("{} {host}…", tr("Đang cài khoá lên", "Installing key on")), false);
        self.job(move || {
            let cmd = format!("mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF '{public}' ~/.ssh/authorized_keys || echo '{public}' >> ~/.ssh/authorized_keys)");
            rt.block_on(ssh::exec(&h, auth.as_ref(), &cmd))?;
            let mut v = vault::load_fresh()?;
            v.hosts.iter_mut().filter(|x| x.name == host).for_each(|x| x.key = key.clone());
            vault::save(&v)?;
            Ok(Done::Vault(v, Some(tr("Đã cài khoá, máy chủ chuyển sang đăng nhập bằng khoá", "Key installed, host now signs in with it"))))
        });
    }

    fn toggle_ai(&mut self, i: usize) {
        let s = &mut self.tabs[i];
        if s.ai.take().is_some() {
            s.focus(&self.ctx);
        } else {
            s.ai = Some(Agent { focus: true, ..Default::default() });
        }
    }

    fn agent_tick(&mut self, i: usize) {
        let s = &mut self.tabs[i];
        if s.ai.as_ref().is_some_and(|a| a.running) {
            let scr = s.screen();
            s.ai.as_mut().unwrap().check(&scr);
        }
        let Some(a) = s.ai.as_mut().filter(|a| a.want) else { return };
        a.want = false;
        a.busy = true;
        let m = a.msgs.clone();
        let (id, v) = (s.key(), self.vault.clone());
        self.job(move || Ok(Done::Agent(id, vault::chat(&v, &m).map_err(|e| format!("{e:#}")))));
    }

    fn ai_bar(&mut self, ui: &mut Ui, r: Rect, i: usize) {
        let ctx = ui.ctx().clone();
        let no_key = self.vault.openrouter_key.is_empty();
        let s = &mut self.tabs[i];
        let term_focus = s.focused(&ctx);
        let Some(a) = s.ai.as_mut() else { return };
        let inner = r.shrink2(vec2(20.0, 14.0));
        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::bottom_up(Align::Min)));
        let bg = c.painter().add(Shape::Noop);
        let mut act = None;
        let te = c
            .horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(24.0, 40.0), Sense::hover());
                ui.painter().text(ir.center(), Align2::CENTER_CENTER, ic::SPARKLE, filled(18.0), pal().accent_soft);
                ui.add_space(6.0);
                let w = ui.available_width() - 44.0;
                let resp = ui::field_w(ui, &mut a.input, tr("Bảo AI làm gì, vd: cài docker", "Tell AI what to do, e.g. install docker"), false, w);
                ui.add_space(4.0);
                if ui::icon_button(ui, ic::X, 36.0).clicked() {
                    act = Some(Ai::Close);
                }
                resp
            })
            .inner;
        if a.msgs.is_empty() && !a.busy {
            c.add_space(10.0);
            c.horizontal(|ui| {
                for (k, (name, ..)) in agent::RECIPES.iter().enumerate() {
                    if ui::chip(ui, &format!("{}  {name}", ic::DOWNLOAD_SIMPLE)).clicked() {
                        act = Some(Ai::Quick(k));
                    }
                }
            });
        }
        if a.busy || a.running {
            c.add_space(10.0);
            c.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(if a.busy { tr("AI đang nghĩ…", "Thinking…") } else { tr("Đang chạy lệnh…", "Running…") }).color(pal().text_soft));
                if a.running && button(ui, tr("Dừng", "Stop"), Kind::Ghost).clicked() {
                    act = Some(Ai::Stop);
                }
            });
        }
        if let Some(cmd) = &a.cmd {
            let red = agent::danger(cmd);
            c.add_space(10.0);
            c.horizontal(|ui| {
                if button(ui, &format!("{}  {}", tr("Chạy", "Run"), ic::ARROW_ELBOW_DOWN_LEFT), if red { Kind::Danger } else { Kind::Primary }).clicked() {
                    act = Some(Ai::Run);
                }
                if button(ui, tr("Bỏ qua", "Skip"), Kind::Ghost).clicked() {
                    act = Some(Ai::Skip);
                }
            });
            c.add_space(8.0);
            Frame::new().fill(pal().field).stroke(Stroke::new(1.0, if red { pal().danger } else { pal().field_border })).corner_radius(8).inner_margin(Margin::symmetric(12, 10)).show(&mut c, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(RichText::new(cmd).font(FontId::monospace(13.0)).color(pal().text)).selectable(true).wrap());
            });
        }
        if !a.note.is_empty() {
            c.add_space(10.0);
            c.add(Label::new(RichText::new(&a.note).font(regular(14.0)).color(if a.err { pal().danger } else { pal().text })).selectable(true).wrap());
        }
        let h = c.min_rect().height() + 28.0;
        let full = Rect::from_min_max(pos2(r.left(), r.bottom() - h), r.max);
        c.painter().set(bg, Shape::rect_filled(full, 0, pal().workspace));
        c.painter().hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0, pal().border));
        if (h - a.h).abs() > 0.5 {
            a.h = h;
            ctx.request_repaint();
        }
        if std::mem::take(&mut a.focus) {
            te.request_focus();
        }
        let (enter, esc) = ctx.input(|x| (x.key_pressed(Key::Enter), x.key_pressed(Key::Escape)));
        let free = !term_focus && (te.has_focus() || te.lost_focus() || ctx.memory(|m| m.focused().is_none()));
        if act.is_none() && free && enter {
            act = if !a.input.trim().is_empty() { Some(Ai::Send) } else if a.cmd.is_some() { Some(Ai::Run) } else { None };
        }
        if act.is_none() && free && esc {
            act = Some(if a.running { Ai::Stop } else { Ai::Close });
        }
        let idle = !a.busy && !a.running;
        match act {
            Some(act @ (Ai::Send | Ai::Quick(_))) if idle => {
                let scr = s.screen();
                let a = s.ai.as_mut().unwrap();
                a.focus = true;
                if no_key {
                    a.note = tr("Chưa có OpenRouter key, thêm trong Cài đặt", "No OpenRouter key, add one in Settings").into();
                    a.err = true;
                } else {
                    let t = match act {
                        Ai::Quick(k) => agent::recipe(k),
                        _ => std::mem::take(&mut a.input),
                    };
                    a.say(t.trim(), &scr);
                }
            }
            Some(Ai::Run) if s.state() != State::Ready => self.toast(tr("Chưa kết nối", "Not connected"), true),
            Some(Ai::Run) => {
                let a = s.ai.as_mut().unwrap();
                a.focus = true;
                if let Some(l) = a.line() {
                    s.send(l);
                }
            }
            Some(Ai::Skip) => {
                let a = s.ai.as_mut().unwrap();
                a.cmd = None;
                a.focus = true;
            }
            Some(Ai::Stop) => {
                s.send("\x03");
                let a = s.ai.as_mut().unwrap();
                a.running = false;
                a.err = false;
                a.note = tr("Đã dừng", "Stopped").into();
            }
            Some(Ai::Close) => {
                s.ai = None;
                s.focus(&ctx);
            }
            _ => {}
        }
    }

    fn terminal(&mut self, ui: &mut Ui, r: Rect, i: usize) {
        if ui.ctx().input_mut(|x| x.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::K)) {
            self.toggle_ai(i);
        }
        let r = match self.tabs[i].ai.as_ref().map(|a| a.h) {
            Some(h) => {
                self.ai_bar(ui, r, i);
                Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - h))
            }
            None => r,
        };
        let s = &mut self.tabs[i];
        if s.state() == State::Ready
            && let Ok(t) = std::env::var("KICK_TEST_TYPE")
            && !std::mem::replace(&mut self.test_typed, true)
        {
            s.send(t.replace("\\n", "\r"));
        }
        s.show(ui, r);
        let state = s.state();
        let msg = match &state {
            State::Ready => return,
            State::Connecting => format!("{} {}…", tr("Đang kết nối", "Connecting to"), s.name),
            State::Lost(e, w) => format!("{} ({e}) · {} {w}s", tr("Mất kết nối", "Connection lost"), tr("nối lại sau", "retrying in")),
            State::Failed(e) => format!("{}: {e}", tr("Không kết nối được", "Could not connect")),
            State::Closed => tr("Phiên đã kết thúc", "Session ended").into(),
        };
        let p = ui.painter();
        let f = medium(13.5);
        let g = p.layout_no_wrap(fit(p, &msg, &f, r.width() - 320.0), f, pal().text);
        let btns = if matches!(state, State::Connecting) { 0.0 } else { 120.0 };
        let br = Rect::from_center_size(pos2(r.center().x, r.top() + 34.0), vec2(g.size().x + 56.0 + btns, 48.0));
        p.rect(br, 10, pal().dialog, Stroke::new(1.0, pal().outline), StrokeKind::Inside);
        let dot = match state {
            State::Failed(_) => pal().danger,
            State::Closed => pal().muted,
            _ => pal().warn,
        };
        p.circle_filled(pos2(br.left() + 20.0, br.center().y), 4.0, dot);
        p.galley(pos2(br.left() + 34.0, br.center().y - g.size().y / 2.0), g, pal().text);
        if btns > 0.0 {
            let mut c = ui.new_child(UiBuilder::new().max_rect(br.shrink(4.0)).layout(Layout::right_to_left(Align::Center)));
            if button_w(&mut c, if matches!(state, State::Lost(..)) { tr("Nối lại", "Reconnect") } else { tr("Thử lại", "Retry") }, Kind::Primary, 100.0).clicked() {
                self.tabs[i].retry();
            }
        }
    }
}

fn del_key(name: &str) -> Confirm<Act> {
    let body = format!("{} {name} {}", tr("Máy chủ đang dùng", "Hosts using"), tr("sẽ không vào được nữa. Gõ lại tên khoá để xoá.", "will lose access. Type the key name to delete."));
    Confirm::new(tr("Xoá khoá?", "Delete key?"), body, tr("Xoá khoá", "Delete key"), Act::DelKey(name.into())).typed(name)
}

fn del_host(name: String) -> Confirm<Act> {
    let body = format!("{} {name} {}", tr("Xoá", "Remove"), tr("khỏi vault trên mọi máy.", "from the vault on every device."));
    Confirm::new(tr("Xoá máy chủ?", "Delete host?"), body, tr("Xoá", "Delete"), Act::DelHost(name))
}

fn kind(public: &str) -> String {
    public.split_whitespace().next().unwrap_or("").trim_start_matches("ssh-").to_uppercase()
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut Ui, _: &mut eframe::Frame) {
        self.poll();
        for i in 0..self.tabs.len() {
            self.agent_tick(i);
        }
        let ctx = root.ctx().clone();
        let screen = root.max_rect();
        root.painter().rect_filled(screen, 0, pal().app_bg);
        let title = Rect::from_min_size(screen.min, vec2(screen.width(), TITLE_H));
        let body = Rect::from_min_max(pos2(screen.left(), title.bottom()), screen.max);

        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            self.tabs.iter().filter(|s| matches!(s.state(), State::Lost(..))).for_each(Session::retry);
        }
        self.was_focused = focused;
        if self.stage == Stage::Main && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Tab)) {
            self.active = match self.active {
                None if !self.tabs.is_empty() => Some(0),
                Some(a) if a + 1 < self.tabs.len() => Some(a + 1),
                _ => None,
            };
            if let Some(a) = self.active {
                self.tabs[a].focus(&ctx);
            }
        }

        if self.stage != Stage::Main {
            self.login(root, body);
        } else if let Some(i) = self.active {
            root.painter().rect_filled(body, 0, pal().app_bg);
            self.terminal(root, body, i);
        } else {
            let nav = Rect::from_min_size(body.min, vec2(NAV_W, body.height()));
            let panel = self.panel.is_some().then(|| Rect::from_min_max(pos2(body.right() - PANEL_W, body.top()), body.max));
            let page = Rect::from_min_max(pos2(nav.right(), body.top()), pos2(panel.map_or(body.right(), |p| p.left()), body.bottom()));
            root.painter().rect_filled(page, 0, pal().workspace);
            self.nav(root, nav);
            let t = ease_in(&ctx, self.page_at, 0.34);
            let mut ui = root.new_child(UiBuilder::new().max_rect(page.shrink2(vec2(28.0, 24.0)).translate(vec2(0.0, 8.0 * (1.0 - t)))).layout(Layout::top_down(Align::Min)));
            ui.multiply_opacity(t);
            match self.page {
                Page::Hosts => self.hosts(&mut ui),
                Page::Keys => self.keys(&mut ui),
                Page::Ai => self.ai(&mut ui),
                Page::Settings => self.settings(&mut ui),
            }
            let pt = ctx.animate_bool_with_time_and_easing(Id::unique("panel_t"), panel.is_some(), 0.34, emath::easing::cubic_out);
            if let Some(pr) = panel {
                self.side_panel(root, pr, pt);
            }
        }
        self.title_bar(root, title);

        if let Some(c) = &mut self.confirm
            && let Some(ok) = c.show(&ctx)
        {
            let c = self.confirm.take().unwrap();
            if ok {
                self.run(c.then);
            }
        }
        if let Some((msg, err, at)) = &self.toast {
            let left = Duration::from_millis(3500).saturating_sub(at.elapsed());
            if left.is_zero() {
                self.toast = None;
            } else {
                let a = (at.elapsed().as_secs_f32() / 0.3).min(left.as_secs_f32() / 0.4).min(1.0);
                if a < 1.0 {
                    ctx.request_repaint();
                } else {
                    ctx.request_repaint_after(left.saturating_sub(Duration::from_millis(400)));
                }
                let a = emath::easing::cubic_out(a);
                let mut p = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("toast")));
                p.multiply_opacity(a);
                let g = p.layout(msg.clone(), medium(13.5), pal().text, 520.0);
                let tr = Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 48.0 + 14.0 * (1.0 - a)), g.size() + vec2(60.0, 24.0));
                p.add(epaint::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(110) }.as_shape(tr, 10));
                p.rect(tr, 10, pal().dialog, Stroke::new(1.0, if *err { pal().danger } else { pal().outline }), StrokeKind::Inside);
                p.text(pos2(tr.left() + 22.0, tr.center().y), Align2::CENTER_CENTER, if *err { ic::WARNING_CIRCLE } else { ic::CHECK_CIRCLE }, regular(16.0), if *err { pal().danger } else { pal().ok });
                p.galley(pos2(tr.left() + 40.0, tr.top() + 12.0), g, pal().text);
            }
        }
    }
}

fn main() -> eframe::Result {
    let vp = ViewportBuilder::default()
        .with_title("KICK Terminal")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([820.0, 520.0])
        .with_drag_and_drop(true)
        .with_icon(match theme::prefs().1 {
            0 => eframe::icon_data::from_png_bytes(include_bytes!("../../assets/kick-round-1024.png")).unwrap_or_default(),
            i => icon::window(ICON_COLORS[i]),
        });
    let vp = if std::env::var_os("KICK_TEST_OFFSCREEN").is_some() { vp.with_position([-6000.0, 40.0]).with_active(false) } else { vp };
    eframe::run_native("KICK Terminal", eframe::NativeOptions { viewport: vp, ..Default::default() }, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
