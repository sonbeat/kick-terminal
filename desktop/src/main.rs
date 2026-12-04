#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod term;
mod theme;
mod ui;

use eframe::egui::*;
use egui_phosphor::regular as ic;
use kick::ssh;
use kick::vault::{self, Host, Vault};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use term::{Session, State};
use theme::*;
use ui::{Confirm, Kind, button, button_w, field, label};

const TITLE_H: f32 = 40.0;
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
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        theme::install(&cc.egui_ctx);
        let (tx, rx) = channel();
        let logged = vault::get_secret("session").is_some();
        let mut app = App {
            ctx: cc.egui_ctx.clone(),
            rt: tokio::runtime::Runtime::new().expect("tokio"),
            tx,
            rx,
            busy: 0,
            stage: if !logged { Stage::Login } else if vault::has_master() { Stage::Main } else { Stage::Unlock },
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
                    self.stage = Stage::Main;
                    self.master.clear();
                    if let Some(m) = msg {
                        self.toast(m, false);
                    }
                }
                Ok(Done::Email(e)) => {
                    self.email = Some(e);
                    self.stage = Stage::Unlock;
                    if vault::has_master() {
                        self.job(|| Ok(Done::Vault(vault::load()?, None)));
                    }
                }
                Ok(Done::Answer(a)) => self.answer = a,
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
                None => return self.toast(format!("Không có key {kn}"), true),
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
                self.edit("Đã xoá host", move |v| Ok(v.hosts.retain(|h| h.name != n)));
            }
            Act::DelKey(n) => {
                self.panel = None;
                self.edit("Đã xoá key", move |v| Ok(v.keys.retain(|k| k.name != n)));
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
        p.rect_filled(r, 0, APP_BG);
        let bar = ui.interact(r, Id::unique("titlebar"), Sense::click_and_drag());
        let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if bar.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
        } else if bar.drag_started_by(PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        logo(ui, pos2(r.left() + 30.0, r.center().y + 1.0), 12.0, TEXT);

        let tab_h = 30.0;
        let y = r.bottom() - tab_h;
        let n = self.tabs.len();
        let space = r.width() - 46.0 - 140.0 - 44.0 - 120.0;
        let tw = if n == 0 { 180.0 } else { (space / n as f32).clamp(90.0, 200.0) };
        let mut close = None;
        let tab = |rect: Rect, active: bool, hovered: bool| {
            if active {
                p.rect_filled(rect, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, WORKSPACE);
            } else if hovered {
                p.rect_filled(rect.shrink2(vec2(0.0, 3.0)), 6, HOVER);
            }
        };
        if self.stage == Stage::Main {
            let home = Rect::from_min_size(pos2(r.left() + 58.0, y), vec2(110.0, tab_h));
            let hr = ui.interact(home, Id::unique("tab_home"), Sense::click());
            tab(home, self.active.is_none(), hr.hovered());
            p.text(pos2(home.left() + 14.0, home.center().y), Align2::LEFT_CENTER, format!("{}  Hosts", ic::SQUARES_FOUR), medium(13.0), if self.active.is_none() { TEXT } else { TEXT_SOFT });
            if hr.clicked() {
                self.active = None;
            }
            let mut x = home.right() + 2.0;
            for (i, s) in self.tabs.iter().enumerate() {
                let tr = Rect::from_min_size(pos2(x, y), vec2(tw, tab_h));
                let resp = ui.interact(tr, Id::unique(("tab", i)), Sense::click());
                let act = self.active == Some(i);
                tab(tr, act, resp.hovered());
                let dot = match s.state() {
                    State::Ready => OK,
                    State::Failed(_) => DANGER,
                    State::Closed => MUTED,
                    _ => WARN,
                };
                p.circle_filled(pos2(tr.left() + 14.0, tr.center().y), 3.5, dot);
                let f = medium(13.0);
                p.text(pos2(tr.left() + 26.0, tr.center().y), Align2::LEFT_CENTER, fit(&p, &s.name, &f, tw - 56.0), f, if act { TEXT } else { TEXT_SOFT });
                let xr = Rect::from_center_size(pos2(tr.right() - 16.0, tr.center().y), vec2(20.0, 20.0));
                let xresp = ui.interact(xr, Id::unique(("tabx", i)), Sense::click());
                if act || resp.hovered() || xresp.hovered() {
                    if xresp.hovered() {
                        p.rect_filled(xr, 4, OUTLINE);
                    }
                    p.text(xr.center(), Align2::CENTER_CENTER, ic::X, regular(12.0), TEXT_SOFT);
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
            let pr = ui.interact(plus, Id::unique("tab_plus"), Sense::click());
            if pr.hovered() {
                p.rect_filled(plus, 6, HOVER);
            }
            p.text(plus.center(), Align2::CENTER_CENTER, ic::PLUS, regular(14.0), TEXT_SOFT);
            if pr.clicked() {
                self.active = None;
                self.page = Page::Hosts;
            }
        }
        if let Some(i) = close {
            self.close_tab(i);
        }

        let mut bx = r.right() - 46.0;
        for (k, icon) in [ic::X, if maxed { ic::CORNERS_IN } else { ic::SQUARE }, ic::MINUS].into_iter().enumerate() {
            let br = Rect::from_min_size(pos2(bx, r.top()), vec2(46.0, r.height()));
            let resp = ui.interact(br, Id::unique(("win", k)), Sense::click());
            if resp.hovered() {
                p.rect_filled(br, 0, if k == 0 { DANGER } else { HOVER });
            }
            p.text(br.center(), Align2::CENTER_CENTER, icon, regular(14.0), if resp.hovered() { TEXT } else { TEXT_SOFT });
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
        logo(&ui, lr.center(), 52.0, TEXT);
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
                    ui.label(RichText::new("Đang chờ trình duyệt…").color(TEXT_SOFT));
                });
                ui.add_space(16.0);
                if button_w(&mut ui, "Huỷ", Kind::Ghost, 360.0).clicked() {
                    self.stage = Stage::Login;
                }
            }
            _ => {
                ui.label(RichText::new(self.email.clone().unwrap_or_default()).color(TEXT_SOFT));
                ui.add_space(6.0);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    label(ui, "Master password");
                    let f = field(ui, &mut self.master, "", true);
                    if !self.err.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new(&self.err).color(DANGER));
                    }
                    ui.add_space(16.0);
                    let go = button_w(ui, if self.busy > 0 { "Đang mở…" } else { "Mở khoá" }, Kind::Primary, 360.0).clicked() || f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if go && self.busy == 0 && !self.master.is_empty() {
                        self.err.clear();
                        let m = self.master.clone();
                        self.job(move || {
                            vault::set_secret("master", &m)?;
                            let v = vault::load_fresh().and_then(|v| vault::save(&v).map(|_| v));
                            if v.is_err() {
                                vault::del_secret("master");
                            }
                            Ok(Done::Vault(v.map_err(|e| e.context("master password không khớp vault trên cloud"))?, None))
                        });
                    }
                    ui.add_space(8.0);
                    if button_w(ui, "Đổi tài khoản", Kind::Ghost, 360.0).clicked() {
                        self.run(Act::Logout);
                    }
                });
            }
        }
    }

    fn nav(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, WORKSPACE);
        p.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, BORDER));
        let items = [(Page::Hosts, ic::HARD_DRIVES, "Hosts"), (Page::Keys, ic::KEY, "Keychain"), (Page::Ai, ic::SPARKLE, "AI"), (Page::Settings, ic::GEAR_SIX, "Cài đặt")];
        for (k, (page, icon, name)) in items.into_iter().enumerate() {
            let ir = Rect::from_min_size(pos2(r.left() + 10.0, r.top() + 14.0 + k as f32 * 40.0), vec2(r.width() - 20.0, 36.0));
            let resp = ui.interact(ir, Id::unique(("nav", k)), Sense::click());
            let on = self.page == page;
            if on {
                p.rect_filled(ir, 8, ACCENT_BG);
            } else if resp.hovered() {
                p.rect_filled(ir, 8, HOVER);
            }
            p.text(pos2(ir.left() + 14.0, ir.center().y), Align2::LEFT_CENTER, icon, regular(17.0), if on { ACCENT_SOFT } else { TEXT_SOFT });
            p.text(pos2(ir.left() + 42.0, ir.center().y), Align2::LEFT_CENTER, name, medium(14.0), if on { TEXT } else { TEXT_SOFT });
            if resp.clicked() && !on {
                self.page = page;
                self.panel = None;
            }
        }
        if self.busy > 0 {
            let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(r.left() + 20.0, r.bottom() - 40.0), vec2(30.0, 30.0))));
            c.spinner();
        }
    }

    fn cards(&mut self, ui: &mut Ui, items: Vec<(String, String, &'static str)>, mut on: impl FnMut(&mut Self, usize, CardHit)) {
        let gap = 12.0;
        let w = ui.available_width();
        let n = (((w + gap) / (260.0 + gap)) as usize).max(1);
        let cw = (w - gap * (n - 1) as f32) / n as f32;
        let rows = items.len().div_ceil(n);
        let (area, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (66.0 + gap)), Sense::hover());
        for (i, (name, sub, icon)) in items.iter().enumerate() {
            let cr = Rect::from_min_size(area.min + vec2((i % n) as f32 * (cw + gap), (i / n) as f32 * (66.0 + gap)), vec2(cw, 66.0));
            let resp = ui.interact(cr, ui.scope_id().with(("card", i, name)), Sense::click());
            let er = Rect::from_center_size(pos2(cr.right() - 24.0, cr.center().y), vec2(30.0, 30.0));
            let eresp = ui.interact(er, ui.scope_id().with(("edit", i, name)), Sense::click());
            let p = ui.painter();
            let hot = resp.hovered() || eresp.hovered();
            p.rect(cr, 12, if hot { HOVER } else { SURFACE }, Stroke::new(1.0, BORDER), StrokeKind::Inside);
            let icr = Rect::from_min_size(cr.min + vec2(13.0, 13.0), vec2(40.0, 40.0));
            p.rect_filled(icr, 10, ACCENT);
            p.text(icr.center(), Align2::CENTER_CENTER, *icon, regular(21.0), ON_ACCENT);
            let f = semibold(14.5);
            p.text(pos2(cr.left() + 66.0, cr.top() + 24.0), Align2::LEFT_CENTER, fit(p, name, &f, cw - 110.0), f, TEXT);
            p.text(pos2(cr.left() + 66.0, cr.top() + 44.0), Align2::LEFT_CENTER, fit(p, sub, &regular(12.5), cw - 110.0), regular(12.5), MUTED);
            if hot {
                if eresp.hovered() {
                    p.rect_filled(er, 6, OUTLINE);
                }
                p.text(er.center(), Align2::CENTER_CENTER, ic::PENCIL_SIMPLE, regular(16.0), TEXT_SOFT);
            }
            if eresp.clicked() {
                on(self, i, CardHit::Edit);
            } else if resp.clicked() {
                on(self, i, CardHit::Open);
            }
            resp.context_menu(|ui| {
                for (label, hit) in [("Mở", CardHit::Open), ("Sửa", CardHit::Edit), ("Xoá", CardHit::Delete)] {
                    if ui.button(label).clicked() {
                        on(self, i, hit);
                        ui.close();
                    }
                }
            });
        }
    }

    fn hosts(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let w = ui.available_width() - 116.0;
            let (r, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
            ui.painter().rect(r, 10, FIELD, Stroke::new(1.0, FIELD_BORDER), StrokeKind::Inside);
            ui.painter().text(pos2(r.left() + 16.0, r.center().y), Align2::LEFT_CENTER, ic::MAGNIFYING_GLASS, regular(17.0), MUTED);
            let te = TextEdit::singleline(&mut self.search).hint_text(RichText::new("Tìm host hoặc ssh user@host…").color(MUTED)).frame(Frame::NONE).font(regular(15.0)).align(Align2::LEFT_CENTER);
            let resp = ui.put(Rect::from_min_max(r.min + vec2(42.0, 0.0), r.max - vec2(12.0, 0.0)), te);
            ui.add_space(8.0);
            let (br, b) = ui.allocate_exact_size(vec2(100.0, 44.0), Sense::click());
            ui.painter().rect_filled(br, 10, if b.hovered() { ACCENT_HOVER } else { ACCENT });
            ui.painter().text(br.center(), Align2::CENTER_CENTER, "Connect", semibold(14.0), ON_ACCENT);
            if b.clicked() || resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                self.quick();
            }
        });
        ui.add_space(16.0);
        if button(ui, &format!("{}  New host", ic::PLUS), Kind::Ghost).clicked() {
            self.open_host(None);
        }
        ui.add_space(22.0);
        ui.label(RichText::new("Hosts").font(semibold(15.0)));
        ui.add_space(10.0);
        let items: Vec<_> = self.filtered().iter().map(|h| (h.name.clone(), format!("ssh, {}", h.user), ic::HARD_DRIVES)).collect();
        if items.is_empty() {
            ui.label(RichText::new(if self.vault.hosts.is_empty() { "Chưa có host" } else { "Không tìm thấy" }).color(MUTED));
            return;
        }
        let names: Vec<String> = items.iter().map(|x| x.0.clone()).collect();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.cards(ui, items, |app, i, hit| {
                let name = names[i].clone();
                match hit {
                    CardHit::Open => app.connect(&name),
                    CardHit::Edit => app.open_host(app.vault.hosts.iter().find(|h| h.name == name).cloned()),
                    CardHit::Delete => app.confirm = Some(Confirm::new("Xoá host?", format!("Xoá {name} khỏi vault trên mọi máy."), "Xoá", Act::DelHost(name))),
                }
            })
        });
    }

    fn keys(&mut self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(150.0, 36.0), Sense::hover());
        let main = Rect::from_min_size(r.min, vec2(116.0, 36.0));
        let caret = Rect::from_min_max(pos2(main.right(), r.top()), r.max);
        let (m, c) = (ui.interact(main, Id::unique("newkey"), Sense::click()), ui.interact(caret, Id::unique("newkey_caret"), Sense::click()));
        let p = ui.painter();
        p.rect(r, 8, Color32::TRANSPARENT, Stroke::new(1.0, OUTLINE), StrokeKind::Inside);
        for (rr, h) in [(main, m.hovered()), (caret, c.hovered())] {
            if h {
                p.rect_filled(rr.shrink(1.0), 7, HOVER);
            }
        }
        p.vline(main.right(), r.y_range().shrink(6.0), Stroke::new(1.0, OUTLINE));
        p.text(main.center(), Align2::CENTER_CENTER, format!("{}  New key", ic::PLUS), semibold(13.5), TEXT);
        p.text(caret.center(), Align2::CENTER_CENTER, ic::CARET_DOWN, regular(13.0), TEXT_SOFT);
        if m.clicked() {
            self.panel = Some(Panel::NewKey(String::new()));
        }
        if c.clicked() {
            self.key_menu = !self.key_menu;
        }
        if self.key_menu {
            let mr = Rect::from_min_size(pos2(r.left(), r.bottom() + 4.0), vec2(200.0, 80.0));
            Area::new(Id::unique("keymenu")).order(Order::Foreground).fixed_pos(mr.min).show(ui.ctx(), |ui| {
                ui.painter().rect(mr, 8, SURFACE, Stroke::new(1.0, OUTLINE), StrokeKind::Inside);
                for (k, (icon, name)) in [(ic::KEY, "Tạo key ED25519"), (ic::FILE_ARROW_UP, "Nhập key có sẵn")].into_iter().enumerate() {
                    let ir = Rect::from_min_size(mr.min + vec2(4.0, 4.0 + k as f32 * 36.0), vec2(192.0, 36.0));
                    let resp = ui.interact(ir, Id::unique(("keymenu", k)), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(ir, 6, HOVER);
                    }
                    ui.painter().text(pos2(ir.left() + 12.0, ir.center().y), Align2::LEFT_CENTER, format!("{icon}  {name}"), regular(14.0), TEXT);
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
        ui.label(RichText::new("Keys").font(semibold(15.0)));
        ui.add_space(10.0);
        if self.vault.keys.is_empty() {
            ui.label(RichText::new("Chưa có key").color(MUTED));
            return;
        }
        let items: Vec<_> = self.vault.keys.iter().map(|k| (k.name.clone(), format!("Type {}", kind(&k.public_key)), ic::KEY)).collect();
        let names: Vec<String> = items.iter().map(|x| x.0.clone()).collect();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.cards(ui, items, |app, i, hit| {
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
            ui.label(RichText::new("Chưa có OpenRouter key").color(MUTED));
            ui.add_space(10.0);
            if button(ui, "Mở Cài đặt", Kind::Ghost).clicked() {
                self.page = Page::Settings;
            }
            return;
        }
        let resp = ui::area(ui, &mut self.question, "Hỏi lệnh Linux, lỗi VPS…  (Ctrl+Enter để gửi)", 4, false);
        ui.add_space(12.0);
        let send = resp.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
        ui.horizontal(|ui| {
            if (button(ui, if self.busy > 0 { "Đang hỏi…" } else { "Hỏi" }, Kind::Primary).clicked() || send) && self.busy == 0 && !self.question.trim().is_empty() {
                let (v, q) = (self.vault.clone(), self.question.clone());
                self.answer.clear();
                self.job(move || Ok(Done::Answer(vault::ask(&v, &q)?)));
            }
            let model = if self.vault.model.is_empty() { vault::DEFAULT_MODEL } else { &self.vault.model };
            ui.label(RichText::new(model).color(MUTED).font(regular(12.5)));
        });
        if !self.answer.is_empty() {
            ui.add_space(16.0);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().fill(SURFACE).stroke(Stroke::new(1.0, BORDER)).corner_radius(12).inner_margin(16).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(&self.answer).font(regular(14.5))).selectable(true));
                });
            });
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        ui.set_max_width(520.0);
        ui.label(RichText::new("Tài khoản").font(semibold(16.0)));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.email.clone().unwrap_or_default()).color(TEXT_SOFT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, &format!("{}  Đăng xuất", ic::SIGN_OUT), Kind::Ghost).clicked() {
                    let mut c = Confirm::new("Đăng xuất?", "Máy này quên vault và master password. Vault trên cloud vẫn còn.", "Đăng xuất", Act::Logout);
                    c.danger = false;
                    self.confirm = Some(c);
                }
            });
        });
        ui.add_space(28.0);
        ui.label(RichText::new("OpenRouter").font(semibold(16.0)));
        label(ui, "API key");
        field(ui, &mut self.ai_key, if self.vault.openrouter_key.is_empty() { "sk-or-…" } else { "Đã lưu · nhập để đổi" }, true);
        label(ui, "Model");
        field(ui, &mut self.model, vault::DEFAULT_MODEL, false);
        ui.add_space(16.0);
        if button(ui, "Lưu", Kind::Primary).clicked() {
            let (key, model) = (std::mem::take(&mut self.ai_key), self.model.trim().to_string());
            self.edit("Đã lưu", move |v| {
                if !key.trim().is_empty() {
                    v.openrouter_key = key.trim().into();
                }
                v.model = model;
                Ok(())
            });
        }
    }

    fn side_panel(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, SURFACE);
        ui.painter().vline(r.left() + 0.5, r.y_range(), Stroke::new(1.0, BORDER));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(24.0, 20.0))).layout(Layout::top_down(Align::Min)));
        let title = match &self.panel {
            Some(Panel::Host { old: Some(_), .. }) => "Sửa host".to_string(),
            Some(Panel::Host { .. }) => "New host".into(),
            Some(Panel::NewKey(_)) => "Tạo key".into(),
            Some(Panel::Import(..)) => "Nhập key".into(),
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
                label(&mut ui, "Tên");
                field(&mut ui, &mut h.name, "vd: vps-sg", false);
                label(&mut ui, "Địa chỉ");
                field(&mut ui, &mut h.host, "IP hoặc domain", false);
                ui.columns(2, |c| {
                    label(&mut c[0], "Port");
                    field(&mut c[0], port, "22", false);
                    label(&mut c[1], "User");
                    field(&mut c[1], &mut h.user, "root", false);
                });
                label(&mut ui, "Đăng nhập bằng");
                ui::pills(&mut ui, &["Mật khẩu", "SSH key"], auth);
                if *auth == 0 {
                    label(&mut ui, "Mật khẩu");
                    field(&mut ui, &mut h.password, "", true);
                } else {
                    label(&mut ui, "Key");
                    let sel = keys.iter().position(|k| *k == h.key);
                    if let Some(i) = ui::select(&mut ui, Id::unique("hostkey"), &keys, sel, if keys.is_empty() { "Chưa có key" } else { "Chọn key" }) {
                        h.key = keys[i].clone();
                    }
                }
                ui.add_space(14.0);
                ui::check(&mut ui, &mut h.tmux, "Giữ phiên khi thoát (tmux)");
                ui.add_space(22.0);
                ui.horizontal(|ui| {
                    if button(ui, "Lưu", Kind::Primary).clicked() {
                        let mut h = h.clone();
                        let old = old.clone();
                        h.name = h.name.trim().into();
                        h.host = h.host.trim().into();
                        act = Some(match port.trim().parse::<u16>() {
                            _ if h.name.is_empty() || h.host.is_empty() => Box::new(|a| a.toast("Thiếu tên hoặc địa chỉ", true)),
                            Err(_) => Box::new(|a| a.toast("Port sai", true)),
                            _ if *auth == 1 && h.key.is_empty() => Box::new(|a| a.toast("Chưa chọn key", true)),
                            Ok(p) => {
                                h.port = p;
                                if *auth == 0 {
                                    h.key.clear()
                                } else {
                                    h.password.clear()
                                }
                                Box::new(move |a| {
                                    a.panel = None;
                                    a.edit("Đã lưu host", move |v| {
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
                        if button(ui, "Connect", Kind::Ghost).clicked() {
                            let o = o.clone();
                            act = Some(Box::new(move |a| a.connect(&o)));
                        }
                        if button(ui, "Xoá", Kind::Ghost).clicked() {
                            act = Some(Box::new(move |a| a.confirm = Some(Confirm::new("Xoá host?", format!("Xoá {o} khỏi vault trên mọi máy."), "Xoá", Act::DelHost(o)))));
                        }
                    }
                });
            }
            Panel::NewKey(name) => {
                label(&mut ui, "Tên key");
                let f = field(&mut ui, name, "vd: laptop", false);
                ui.add_space(18.0);
                if (button(&mut ui, "Tạo key ED25519", Kind::Primary).clicked() || f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) && !name.trim().is_empty() {
                    let n = name.trim().to_string();
                    act = Some(Box::new(move |a| {
                        a.panel = Some(Panel::Key(n.clone(), None));
                        a.edit("Đã tạo key", move |v| {
                            let k = vault::keygen(&n)?;
                            v.keys.retain(|x| x.name != k.name);
                            v.keys.push(k);
                            Ok(())
                        })
                    }));
                }
            }
            Panel::Import(name, pem) => {
                label(&mut ui, "Tên key");
                field(&mut ui, name, "vd: id_ed25519", false);
                label(&mut ui, "Private key");
                let (dr, dresp) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::click());
                let hover = dresp.hovered() || ui.input(|i| !i.raw.hovered_files.is_empty());
                ui.painter().rect(dr, 10, if hover { ACCENT_BG } else { FIELD }, Stroke::new(1.0, if hover { ACCENT } else { FIELD_BORDER }), StrokeKind::Inside);
                ui.painter().text(dr.center(), Align2::CENTER_CENTER, format!("{}  Kéo file key vào đây hoặc bấm để chọn", ic::FILE_ARROW_UP), regular(13.5), TEXT_SOFT);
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
                if button(&mut ui, "Nhập", Kind::Primary).clicked() && !name.trim().is_empty() && !pem.trim().is_empty() {
                    let (n, p) = (name.trim().to_string(), pem.clone());
                    act = Some(Box::new(move |a| {
                        a.panel = Some(Panel::Key(n.clone(), None));
                        a.edit("Đã nhập key", move |v| {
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
                label(&mut ui, "Loại");
                ui.label(kind(&k.public_key));
                label(&mut ui, "Public key");
                Frame::new().fill(FIELD).stroke(Stroke::new(1.0, FIELD_BORDER)).corner_radius(8).inner_margin(12).show(&mut ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new(&k.public_key).font(FontId::monospace(12.0)).color(TEXT_SOFT)).selectable(true).wrap());
                });
                ui.add_space(10.0);
                if button(&mut ui, &format!("{}  Copy public key", ic::COPY), Kind::Ghost).clicked() {
                    let pk = k.public_key.clone();
                    act = Some(Box::new(move |a| {
                        a.ctx.copy_text(pk);
                        a.toast("Đã copy", false);
                    }));
                }
                label(&mut ui, "Cài lên VPS");
                if let Some(i) = ui::select(&mut ui, Id::unique("pushhost"), &hosts, *target, if hosts.is_empty() { "Chưa có host" } else { "Chọn host" }) {
                    *target = Some(i);
                }
                ui.add_space(10.0);
                let (kn, tg) = (name.clone(), target.and_then(|i| hosts.get(i).cloned()));
                ui.horizontal(|ui| {
                    if button(ui, "Cài key", Kind::Primary).clicked() {
                        act = Some(Box::new(move |a| match tg {
                            Some(t) => a.push_key(kn, t),
                            None => a.toast("Chưa chọn host", true),
                        }));
                    }
                    let n = name.clone();
                    if button(ui, "Xoá key", Kind::Ghost).clicked() {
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
        self.toast(format!("Đang cài key lên {host}…"), false);
        self.job(move || {
            let cmd = format!("mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF '{public}' ~/.ssh/authorized_keys || echo '{public}' >> ~/.ssh/authorized_keys)");
            rt.block_on(ssh::exec(&h, auth.as_ref(), &cmd))?;
            let mut v = vault::load_fresh()?;
            v.hosts.iter_mut().filter(|x| x.name == host).for_each(|x| x.key = key.clone());
            vault::save(&v)?;
            Ok(Done::Vault(v, Some("Đã cài key, host chuyển sang đăng nhập bằng key")))
        });
    }

    fn terminal(&mut self, ui: &mut Ui, r: Rect, i: usize) {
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
            State::Connecting => format!("Đang kết nối {}…", s.name),
            State::Lost(e, w) => format!("Mất kết nối ({e}) · nối lại sau {w}s"),
            State::Failed(e) => format!("Không kết nối được: {e}"),
            State::Closed => "Phiên đã kết thúc".into(),
        };
        let p = ui.painter();
        let f = medium(13.5);
        let g = p.layout_no_wrap(fit(p, &msg, &f, r.width() - 320.0), f, TEXT);
        let btns = if matches!(state, State::Connecting) { 0.0 } else { 120.0 };
        let br = Rect::from_center_size(pos2(r.center().x, r.top() + 34.0), vec2(g.size().x + 56.0 + btns, 44.0));
        p.rect(br, 10, DIALOG, Stroke::new(1.0, OUTLINE), StrokeKind::Inside);
        let dot = match state {
            State::Failed(_) => DANGER,
            State::Closed => MUTED,
            _ => WARN,
        };
        p.circle_filled(pos2(br.left() + 20.0, br.center().y), 4.0, dot);
        p.galley(pos2(br.left() + 34.0, br.center().y - g.size().y / 2.0), g, TEXT);
        if btns > 0.0 {
            let mut c = ui.new_child(UiBuilder::new().max_rect(br.shrink(4.0)).layout(Layout::right_to_left(Align::Center)));
            if button_w(&mut c, if matches!(state, State::Lost(..)) { "Nối lại" } else { "Thử lại" }, Kind::Primary, 100.0).clicked() {
                self.tabs[i].retry();
            }
        }
    }
}

fn del_key(name: &str) -> Confirm<Act> {
    Confirm::new("Xoá key?", format!("Host đang dùng {name} sẽ không vào được nữa. Gõ lại tên key để xoá."), "Xoá key", Act::DelKey(name.into())).typed(name)
}

fn kind(public: &str) -> String {
    public.split_whitespace().next().unwrap_or("").trim_start_matches("ssh-").to_uppercase()
}

fn resize_edges(ctx: &Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let r = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let m = 5.0;
    let (l, rt, t, b) = (pos.x < r.left() + m, pos.x > r.right() - m, pos.y < r.top() + m, pos.y > r.bottom() - m);
    use ResizeDirection::*;
    let (dir, icon) = match (l, rt, t, b) {
        (true, _, true, _) => (NorthWest, CursorIcon::ResizeNwSe),
        (_, true, true, _) => (NorthEast, CursorIcon::ResizeNeSw),
        (true, _, _, true) => (SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (SouthEast, CursorIcon::ResizeNwSe),
        (true, ..) => (West, CursorIcon::ResizeHorizontal),
        (_, true, ..) => (East, CursorIcon::ResizeHorizontal),
        (_, _, true, _) => (North, CursorIcon::ResizeVertical),
        (_, _, _, true) => (South, CursorIcon::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(icon);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut Ui, _: &mut eframe::Frame) {
        self.poll();
        let ctx = root.ctx().clone();
        let screen = root.max_rect();
        root.painter().rect_filled(screen, 0, APP_BG);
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
            root.painter().rect_filled(body, 0, APP_BG);
            self.terminal(root, body, i);
        } else {
            let nav = Rect::from_min_size(body.min, vec2(NAV_W, body.height()));
            let panel = self.panel.is_some().then(|| Rect::from_min_max(pos2(body.right() - PANEL_W, body.top()), body.max));
            let page = Rect::from_min_max(pos2(nav.right(), body.top()), pos2(panel.map_or(body.right(), |p| p.left()), body.bottom()));
            root.painter().rect_filled(page, 0, WORKSPACE);
            self.nav(root, nav);
            let mut ui = root.new_child(UiBuilder::new().max_rect(page.shrink2(vec2(28.0, 24.0))).layout(Layout::top_down(Align::Min)));
            match self.page {
                Page::Hosts => self.hosts(&mut ui),
                Page::Keys => self.keys(&mut ui),
                Page::Ai => self.ai(&mut ui),
                Page::Settings => self.settings(&mut ui),
            }
            if let Some(pr) = panel {
                self.side_panel(root, pr);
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
                ctx.request_repaint_after(left);
                let p = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("toast")));
                let g = p.layout(msg.clone(), medium(13.5), TEXT, 520.0);
                let tr = Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 48.0), g.size() + vec2(60.0, 24.0));
                p.rect(tr, 10, DIALOG, Stroke::new(1.0, if *err { DANGER } else { OUTLINE }), StrokeKind::Inside);
                p.text(pos2(tr.left() + 22.0, tr.center().y), Align2::CENTER_CENTER, if *err { ic::WARNING_CIRCLE } else { ic::CHECK_CIRCLE }, regular(16.0), if *err { DANGER } else { OK });
                p.galley(pos2(tr.left() + 40.0, tr.top() + 12.0), g, TEXT);
            }
        }
        resize_edges(&ctx);
    }
}

fn main() -> eframe::Result {
    let vp = ViewportBuilder::default()
        .with_title("KICK Terminal")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([820.0, 520.0])
        .with_decorations(false)
        .with_drag_and_drop(true)
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../assets/kick-round-1024.png")).unwrap_or_default());
    let vp = if std::env::var_os("KICK_TEST_OFFSCREEN").is_some() { vp.with_position([-6000.0, 40.0]).with_active(false) } else { vp };
    eframe::run_native("KICK Terminal", eframe::NativeOptions { viewport: vp, ..Default::default() }, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
