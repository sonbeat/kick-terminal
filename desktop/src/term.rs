use crate::theme::*;
use alacritty_terminal::event::{Event as TEvent, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, Term, TermMode, cell::Flags, color::Colors, search::{Match, RegexIter, RegexSearch}};
use alacritty_terminal::vte::ansi::{Color as TColor, CursorShape, Processor, Rgb};
use eframe::egui::*;
use kick::{ssh, tr};
use kick::vault::{Host, Key as SshKey};
use russh::{ChannelMsg, Disconnect};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const PAD: f32 = 8.0;
const FONT: f32 = 14.0;
const FG: Color32 = hex(0xeeeeee);

const ANSI: [u32; 16] = [
    0x2b2b2b, 0xe5484d, 0x59d685, 0xf0c674, 0x64b5ff, 0xb8adff, 0x6cd7d0, 0xcecece, //
    0x6e6e6e, 0xff6b70, 0x7fe8a5, 0xffd98a, 0x8cc8ff, 0xcec3ff, 0x9cefe8, 0xfefefe,
];

pub enum Cmd {
    Data(Vec<u8>),
    Resize(u16, u16),
    Retry,
    Close,
}

#[derive(Clone, PartialEq)]
pub enum State {
    Connecting,
    Ready,
    Lost(String, u64),
    Failed(String),
    Closed,
}

struct Size(usize, usize);

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.1
    }
    fn screen_lines(&self) -> usize {
        self.1
    }
    fn columns(&self) -> usize {
        self.0
    }
}

#[derive(Default)]
struct Extra {
    clip: Option<String>,
    win: (u16, u16, u16, u16),
}

#[derive(Clone)]
struct Listener {
    tx: UnboundedSender<Cmd>,
    extra: Arc<Mutex<Extra>>,
}

impl EventListener for Listener {
    fn send_event(&self, e: TEvent) {
        match e {
            TEvent::PtyWrite(s) => drop(self.tx.send(Cmd::Data(s.into_bytes()))),
            TEvent::ClipboardStore(_, s) => self.extra.lock().unwrap().clip = Some(s),
            // tmux hỏi màu nền/chữ lúc attach, không trả lời thì nó chờ 5s mới gõ mượt
            TEvent::ColorRequest(i, f) => {
                let c = if i < 256 { indexed(i as u8) } else { named(i) };
                drop(self.tx.send(Cmd::Data(f(Rgb { r: c.r(), g: c.g(), b: c.b() }).into_bytes())));
            }
            TEvent::TextAreaSizeRequest(f) => {
                let (num_cols, num_lines, cell_width, cell_height) = self.extra.lock().unwrap().win;
                drop(self.tx.send(Cmd::Data(f(WindowSize { num_lines, num_cols, cell_width, cell_height }).into_bytes())));
            }
            _ => {}
        }
    }
}

struct Emu {
    term: Term<Listener>,
    parser: Processor,
}

pub struct Session {
    pub name: String,
    pub at: (String, u16),
    emu: Arc<Mutex<Emu>>,
    tx: UnboundedSender<Cmd>,
    state: Arc<Mutex<State>>,
    extra: Arc<Mutex<Extra>>,
    size: (usize, usize),
    wheel: f32,
    // Giữ Alt lúc nhấn chuột: kéo vào app trong terminal (tmux, vim) thay vì bôi đen
    raw: bool,
    // Chữ đang bôi đen, lưu lúc thả chuột
    picked: Option<String>,
    id: Id,
    pub files: Option<crate::sftp::Files>,
    pub show_files: bool,
    pub seen: State,
    pub since: Option<Instant>,
}

impl Session {
    pub fn open(rt: &tokio::runtime::Handle, ctx: &Context, h: Host, k: Option<SshKey>, n: u64) -> Self {
        let (tx, rx) = unbounded_channel();
        let extra = Arc::new(Mutex::new(Extra::default()));
        let cfg = Config { scrolling_history: 10_000, ..Default::default() };
        let term = Term::new(cfg, &Size(100, 30), Listener { tx: tx.clone(), extra: extra.clone() });
        let emu = Arc::new(Mutex::new(Emu { term, parser: Processor::new() }));
        let state = Arc::new(Mutex::new(State::Connecting));
        rt.spawn(run(h.clone(), k, rx, emu.clone(), state.clone(), ctx.clone()));
        Session { name: h.name, at: (h.host, h.port), emu, tx, state, extra, size: (100, 30), wheel: 0.0, raw: false, picked: None, id: Id::unique(("term", n)), files: None, show_files: false, seen: State::Connecting, since: None }
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    pub fn ended(&mut self) -> Option<(bool, &'static str, String)> {
        let s = self.since.take()?.elapsed().as_secs();
        Some((false, tr("Đã ngắt", "Disconnected"), format!("{} · {:02}:{:02}:{:02}", self.name, s / 3600, s / 60 % 60, s % 60)))
    }

    pub fn retry(&self) {
        self.tx.send(Cmd::Retry).ok();
    }

    pub fn focus(&self, ctx: &Context) {
        ctx.memory_mut(|m| m.request_focus(self.id));
    }

    pub fn send(&self, b: impl Into<Vec<u8>>) {
        self.tx.send(Cmd::Data(b.into())).ok();
    }

    pub fn key(&self) -> Id {
        self.id
    }

    /// 80 dòng cuối màn hình
    pub fn screen(&self) -> String {
        let g = self.emu.lock().unwrap();
        let t = &g.term;
        let rows = t.screen_lines() as i32;
        let top = (rows - 80).max(-(t.history_size() as i32));
        let s = t.bounds_to_string(Point::new(Line(top), Column(0)), Point::new(Line(rows - 1), t.last_column()));
        s.lines().map(str::trim_end).collect::<Vec<_>>().join("
").trim().to_string()
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        let mono = FontId::monospace(FONT);
        let bold = FontId::new(FONT, FontFamily::Name("mono-bold".into()));
        let p = ui.painter_at(rect);
        let cw = p.layout_no_wrap("M".repeat(100), mono.clone(), FG).size().x / 100.0;
        let ch = (FONT * 1.3).round();
        let origin = rect.min + vec2(PAD, PAD);
        let cols = (((rect.width() - PAD * 2.0) / cw) as usize).max(2);
        let rows = (((rect.height() - PAD * 2.0) / ch) as usize).max(2);

        let resp = ui.interact(rect, self.id, Sense::click_and_drag());
        if resp.clicked() || resp.secondary_clicked() || resp.drag_started() {
            resp.request_focus();
        }
        let focused = resp.has_focus();
        if focused {
            ui.memory_mut(|m| m.set_focus_lock_filter(self.id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        }
        if resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::Text);
        }
        if let Some(c) = self.extra.lock().unwrap().clip.take() {
            ctx.copy_text(c);
        }

        let mut guard = self.emu.lock().unwrap();
        let Emu { term, parser } = &mut *guard;
        if let Some(t) = parser.sync_timeout().sync_timeout() {
            let now = Instant::now();
            if t <= now {
                parser.stop_sync(term);
            } else {
                ctx.request_repaint_after(t - now);
            }
        }
        if (cols, rows) != self.size {
            self.size = (cols, rows);
            term.resize(Size(cols, rows));
            self.tx.send(Cmd::Resize(cols as u16, rows as u16)).ok();
            self.extra.lock().unwrap().win = (cols as u16, rows as u16, cw as u16, ch as u16);
        }
        let mode = *term.mode();
        let cell_at = |pos: Pos2, off: usize| {
            let x = ((pos.x - origin.x) / cw).max(0.0);
            let col = (x as usize).min(cols - 1);
            let row = (((pos.y - origin.y) / ch).max(0.0) as usize).min(rows - 1);
            let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
            (Point::new(Line(row as i32 - off as i32), Column(col)), side, col, row)
        };
        let off = term.grid().display_offset();
        let m = ui.input(|i| i.modifiers);
        let mouse_app = mode.intersects(TermMode::MOUSE_MODE) && !m.shift;

        // Chữ dưới vùng bôi đen đã đổi (tmux vẽ lại, cuộn đi) thì bỏ bôi đen
        if self.picked.is_some() && self.picked != term.selection_to_string() {
            self.picked = None;
            term.selection = None;
        }
        let link = resp.hover_pos().filter(|_| m.command).and_then(|p| link_at(term, cell_at(p, off).0));
        if link.is_some() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }

        // Chuột: kéo là bôi đen, bấm thì app trong terminal nhận, Ctrl + bấm mở link
        if let Some(pos) = resp.interact_pointer_pos().or(resp.hover_pos()) {
            let (pt, side, col, row) = cell_at(pos, off);
            let to_app = |b: u8, press: bool| self.tx.send(Cmd::Data(mouse_seq(mode, b, col, row, press))).ok();
            let (down, up, mid_down, mid_up, from) = ui.input(|i| {
                let p = &i.pointer;
                (p.button_pressed(PointerButton::Primary), p.button_released(PointerButton::Primary), p.button_pressed(PointerButton::Middle), p.button_released(PointerButton::Middle), p.press_origin())
            });
            if mouse_app && resp.hovered() && (mid_down || mid_up) {
                to_app(1, mid_down);
            }
            if down && resp.hovered() {
                self.raw = mouse_app && m.alt;
                if self.raw {
                    term.selection = None;
                    to_app(0, true);
                }
            }
            if self.raw {
                if up {
                    self.raw = false;
                    to_app(0, false);
                } else if resp.dragged() && resp.drag_delta() != Vec2::ZERO && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                    to_app(32, true);
                }
            } else if resp.drag_started_by(PointerButton::Primary) {
                let (pt0, side0, ..) = cell_at(from.unwrap_or(pos), off);
                let mut s = Selection::new(SelectionType::Simple, pt0, side0);
                s.update(pt, side);
                term.selection = Some(s);
                self.picked = None;
            } else if resp.dragged_by(PointerButton::Primary) {
                if let Some(s) = &mut term.selection {
                    s.update(pt, side);
                }
            } else if resp.drag_stopped_by(PointerButton::Primary) {
                self.picked = term.selection_to_string();
            } else if resp.triple_clicked() || resp.double_clicked() {
                let kind = if resp.triple_clicked() { SelectionType::Lines } else { SelectionType::Semantic };
                let mut s = Selection::new(kind, pt, side);
                s.update(pt, side);
                term.selection = Some(s);
                self.picked = term.selection_to_string();
            } else if resp.clicked() {
                term.selection = None;
                if let Some((url, _)) = &link {
                    ctx.open_url(OpenUrl::new_tab(url));
                } else if mouse_app && !m.command {
                    to_app(0, true);
                    to_app(0, false);
                }
            }
            // Chuột phải: copy hoặc dán
            if resp.secondary_clicked() {
                match term.selection_to_string().filter(|s| !s.is_empty()) {
                    Some(s) => {
                        ctx.copy_text(s);
                        term.selection = None;
                    }
                    None => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
                }
            }
        }
        if resp.hovered() {
            self.wheel += ui.input(|i| i.smooth_scroll_delta.y) / ch;
            let n = self.wheel.trunc() as i32;
            self.wheel -= n as f32;
            if n != 0 {
                if mouse_app {
                    let (_, _, col, row) = cell_at(ui.input(|i| i.pointer.hover_pos()).unwrap_or(origin), off);
                    for _ in 0..n.abs().min(10) {
                        self.send(mouse_seq(mode, if n > 0 { 64 } else { 65 }, col, row, true));
                    }
                } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                    let k = if mode.contains(TermMode::APP_CURSOR) { ["\x1bOA", "\x1bOB"] } else { ["\x1b[A", "\x1b[B"] };
                    self.send(k[(n < 0) as usize].repeat(n.unsigned_abs() as usize));
                } else {
                    term.scroll_display(Scroll::Delta(n));
                }
            }
        }

        // Bàn phím
        if focused {
            let cursor = term.grid().cursor.point;
            let cr = Rect::from_min_size(origin + vec2(cursor.column.0 as f32 * cw, (cursor.line.0 + off as i32) as f32 * ch), vec2(cw, ch));
            ctx.output_mut(|o| o.ime = Some(output::IMEOutput { purpose: IMEPurpose::Normal, rect, cursor_rect: cr, should_interrupt_composition: false }));
            let events = ui.input(|i| i.events.clone());
            let mut typed = false;
            for e in events {
                let out: Option<Vec<u8>> = match e {
                    Event::Text(t) => Some(if m.alt && !m.ctrl { format!("\x1b{t}") } else { t }.into_bytes()),
                    Event::Ime(ImeEvent::Commit(t)) => Some(t.into_bytes()),
                    Event::Paste(t) => {
                        let t = t.replace("\r\n", "\r").replace('\n', "\r");
                        Some(if mode.contains(TermMode::BRACKETED_PASTE) { format!("\x1b[200~{t}\x1b[201~") } else { t }.into_bytes())
                    }
                    Event::Copy => match term.selection_to_string().filter(|s| !s.is_empty()) {
                        Some(s) => {
                            ctx.copy_text(s);
                            term.selection = None;
                            None
                        }
                        None => Some(vec![3]),
                    },
                    Event::Cut => Some(vec![0x18]),
                    Event::Key { key: Key::PageUp | Key::PageDown, pressed: true, modifiers, .. } if modifiers.shift && !mode.contains(TermMode::ALT_SCREEN) => {
                        term.scroll_display(if ui.input(|i| i.key_pressed(Key::PageUp)) { Scroll::PageUp } else { Scroll::PageDown });
                        None
                    }
                    Event::Key { key, pressed: true, modifiers, .. } => key_bytes(key, modifiers, mode.contains(TermMode::APP_CURSOR)),
                    _ => None,
                };
                if let Some(b) = out {
                    typed = true;
                    self.send(b);
                }
            }
            if typed {
                term.selection = None;
                term.scroll_display(Scroll::Bottom);
            }
        }

        // Vẽ
        let off = term.grid().display_offset();
        let content = term.renderable_content();
        let colors = content.colors;
        let sel = content.selection;
        let bg0 = pal().app_bg;
        p.rect_filled(rect, 0, bg0);
        let mut texts: Vec<(usize, usize, String, Color32, bool, Flags)> = vec![];
        for cell in content.display_iter {
            let row = (cell.point.line.0 + off as i32) as usize;
            let col = cell.point.column.0;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let mut fg = color(cell.fg, colors);
            let mut bg = color(cell.bg, colors);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = fg.gamma_multiply(0.66);
            }
            if sel.is_some_and(|s| s.contains(cell.point)) {
                (fg, bg) = (Color32::BLACK, pal().accent);
            }
            let w = if cell.flags.contains(Flags::WIDE_CHAR) { 2.0 } else { 1.0 };
            let at = origin + vec2(col as f32 * cw, row as f32 * ch);
            if bg != bg0 {
                p.rect_filled(Rect::from_min_size(at, vec2(cw * w, ch)), 0, bg);
            }
            if cell.flags.contains(Flags::HIDDEN) || cell.c == ' ' && cell.flags.intersection(Flags::ALL_UNDERLINES | Flags::STRIKEOUT).is_empty() {
                continue;
            }
            let mut s = String::from(cell.c);
            if let Some(z) = cell.zerowidth() {
                s.extend(z);
            }
            let b = cell.flags.contains(Flags::BOLD);
            let mut style = cell.flags & (Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
            if link.as_ref().is_some_and(|(_, r)| r.contains(&cell.point)) {
                style |= Flags::UNDERLINE;
            }
            // Gộp chữ ASCII liền nhau cùng kiểu để vẽ một lần
            match texts.last_mut() {
                Some((r, c, t, f, bb, st)) if *r == row && *c + t.chars().count() == col && *f == fg && *bb == b && *st == style && cell.c.is_ascii() && t.is_ascii() && w == 1.0 => t.push(cell.c),
                _ => texts.push((row, col, s, fg, b, style)),
            }
        }
        let cur = content.cursor;
        if cur.shape != CursorShape::Hidden && off == 0 {
            let at = origin + vec2(cur.point.column.0 as f32 * cw, (cur.point.line.0 + off as i32) as f32 * ch);
            let r = Rect::from_min_size(at, vec2(cw, ch));
            match (cur.shape, focused) {
                (CursorShape::Beam, _) => drop(p.rect_filled(Rect::from_min_size(at, vec2(2.0, ch)), 0, pal().accent)),
                (CursorShape::Underline, _) => drop(p.rect_filled(Rect::from_min_size(at + vec2(0.0, ch - 2.0), vec2(cw, 2.0)), 0, pal().accent)),
                (_, true) => drop(p.rect_filled(r, 0, pal().accent)),
                _ => drop(p.rect_stroke(r, 0, Stroke::new(1.0, pal().accent), StrokeKind::Inside)),
            }
        }
        for (row, col, t, fg, b, style) in texts {
            let at = origin + vec2(col as f32 * cw, row as f32 * ch + (ch - FONT * 1.17) / 2.0);
            let r = p.text(at, Align2::LEFT_TOP, &t, if b { bold.clone() } else { mono.clone() }, fg);
            let y = origin.y + row as f32 * ch;
            if style.intersects(Flags::ALL_UNDERLINES) {
                p.hline(r.x_range(), y + ch - 2.0, Stroke::new(1.0, fg));
            }
            if style.contains(Flags::STRIKEOUT) {
                p.hline(r.x_range(), y + ch / 2.0, Stroke::new(1.0, fg));
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.tx.send(Cmd::Close).ok();
    }
}

static URL: LazyLock<Mutex<RegexSearch>> = LazyLock::new(|| Mutex::new(RegexSearch::new(r#"https?://[^\s\x00-\x1f\x7f<>"'`{}|\\^]+"#).expect("url regex")));

/// Link web tại ô `at` (app gắn sẵn bằng OSC 8, hoặc địa chỉ nằm trong chữ) và vùng ô của nó
fn link_at<T: EventListener>(term: &Term<T>, at: Point) -> Option<(String, Match)> {
    let grid = term.grid();
    if let Some(h) = grid[at].hyperlink() {
        let same = |c: &usize| grid[at.line][Column(*c)].hyperlink().as_ref() == Some(&h);
        let first = (0..at.column.0).rev().take_while(same).last().unwrap_or(at.column.0);
        let last = (at.column.0..term.columns()).take_while(same).last().unwrap_or(at.column.0);
        let web = h.uri().starts_with("https://") || h.uri().starts_with("http://");
        return web.then(|| (h.uri().to_string(), Point::new(at.line, Column(first))..=Point::new(at.line, Column(last))));
    }
    let (from, to) = (term.line_search_left(at), term.line_search_right(at));
    let hit = RegexIter::new(from, to, Direction::Right, term, &mut URL.lock().unwrap()).find(|r| r.contains(&at))?;
    let mut url = term.bounds_to_string(*hit.start(), *hit.end());
    // Dấu câu và ngoặc đóng thừa ở cuối là của câu văn, không phải của link
    let mut cut = 0;
    while let Some(c) = url.chars().last() {
        let extra = |open: char| url.matches(open).count() < url.matches(c).count();
        if !(matches!(c, '.' | ',' | ';' | ':' | '!' | '?') || c == ')' && extra('(') || c == ']' && extra('[')) {
            break;
        }
        url.pop();
        cut += 1;
    }
    let r = *hit.start()..=hit.end().sub(term, Boundary::Grid, cut);
    r.contains(&at).then_some((url, r))
}

fn mouse_seq(mode: TermMode, b: u8, col: usize, row: usize, press: bool) -> Vec<u8> {
    if mode.contains(TermMode::SGR_MOUSE) {
        format!("\x1b[<{b};{};{}{}", col + 1, row + 1, if press { 'M' } else { 'm' }).into_bytes()
    } else {
        let b = if press { b } else { 3 };
        vec![0x1b, b'[', b'M', 32 + b, (33 + col.min(222)) as u8, (33 + row.min(222)) as u8]
    }
}

fn key_bytes(k: Key, m: Modifiers, app: bool) -> Option<Vec<u8>> {
    let n = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let csi = |c: char| if n > 1 { format!("\x1b[1;{n}{c}") } else if app { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
    let ss3 = |c: char| if n > 1 { format!("\x1b[1;{n}{c}") } else { format!("\x1bO{c}") };
    let tilde = |x: u8| if n > 1 { format!("\x1b[{x};{n}~") } else { format!("\x1b[{x}~") };
    let s = match k {
        Key::ArrowUp => csi('A'),
        Key::ArrowDown => csi('B'),
        Key::ArrowRight => csi('C'),
        Key::ArrowLeft => csi('D'),
        Key::Home => csi('H'),
        Key::End => csi('F'),
        Key::Enter if m.shift || m.alt => "\x1b\r".into(),
        Key::Enter => "\r".into(),
        Key::Backspace if m.ctrl => "\x08".into(),
        Key::Backspace if m.alt => "\x1b\x7f".into(),
        Key::Backspace => "\x7f".into(),
        Key::Tab if m.shift => "\x1b[Z".into(),
        Key::Tab => "\t".into(),
        Key::Escape => "\x1b".into(),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => ss3('P'),
        Key::F2 => ss3('Q'),
        Key::F3 => ss3('R'),
        Key::F4 => ss3('S'),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        _ if m.ctrl => {
            let name = k.name();
            let c = match k {
                Key::Space | Key::Num2 => 0,
                Key::OpenBracket => 0x1b,
                Key::Backslash => 0x1c,
                Key::CloseBracket => 0x1d,
                Key::Minus | Key::Slash => 0x1f,
                _ if name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic() => name.as_bytes()[0].to_ascii_lowercase() & 0x1f,
                _ => return None,
            };
            return Some(if m.alt { vec![0x1b, c] } else { vec![c] });
        }
        _ => return None,
    };
    Some(s.into_bytes())
}

fn color(c: TColor, colors: &Colors) -> Color32 {
    let rgb = |Rgb { r, g, b }: Rgb| Color32::from_rgb(r, g, b);
    let c = match c {
        TColor::Spec(x) => rgb(x),
        TColor::Named(n) => colors[n].map(rgb).unwrap_or_else(|| named(n as usize)),
        TColor::Indexed(i) => colors[i as usize].map(rgb).unwrap_or_else(|| indexed(i)),
    };
    if pal().mono {
        let [r, g, b, _] = c.to_array();
        return Color32::from_gray(((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8);
    }
    c
}

fn named(n: usize) -> Color32 {
    match n {
        i @ 0..16 => hex(ANSI[i]),
        256 | 267 => FG,
        257 => pal().app_bg,
        258 => pal().accent,
        i @ 259..=266 => hex(ANSI[i - 259]).gamma_multiply(0.66),
        _ => FG.gamma_multiply(0.66),
    }
}

fn indexed(i: u8) -> Color32 {
    match i {
        0..16 => hex(ANSI[i as usize]),
        16..232 => {
            let v = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
            let i = i - 16;
            Color32::from_rgb(v(i / 36), v(i / 6 % 6), v(i % 6))
        }
        _ => Color32::from_gray(8 + (i - 232) * 10),
    }
}

async fn run(h: Host, k: Option<SshKey>, mut rx: UnboundedReceiver<Cmd>, emu: Arc<Mutex<Emu>>, state: Arc<Mutex<State>>, ctx: Context) {
    let set = |s: State| {
        *state.lock().unwrap() = s;
        ctx.request_repaint();
    };
    let mut wait = 1;
    let mut ever = false;
    loop {
        set(State::Connecting);
        let mut ready = false;
        let r = once(&h, k.as_ref(), &mut rx, &emu, &set, &ctx, &mut ready).await;
        ever |= ready;
        if ready {
            wait = 1;
        }
        // Đã từng vào được thì tự nối lại mãi, chỉ dừng khi đóng tab
        let auto = match r {
            Ok(true) => return,
            Ok(false) => {
                set(State::Closed);
                false
            }
            Err(e) if ever && !ssh::key_changed(&e.to_string()) => {
                set(State::Lost(format!("{e:#}"), wait));
                true
            }
            Err(e) => {
                set(State::Failed(format!("{e:#}")));
                false
            }
        };
        let sleep = tokio::time::sleep(Duration::from_secs(wait));
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep, if auto => break,
                c = rx.recv() => match c {
                    None | Some(Cmd::Close) => return,
                    Some(Cmd::Retry) => break,
                    _ => {}
                },
            }
        }
        if auto {
            wait = (wait * 2).min(20);
        }
    }
}

async fn once(h: &Host, k: Option<&SshKey>, rx: &mut UnboundedReceiver<Cmd>, emu: &Mutex<Emu>, set: &impl Fn(State), ctx: &Context, ready: &mut bool) -> anyhow::Result<bool> {
    let s = ssh::connect(h, k).await?;
    let mut c = s.channel_open_session().await?;
    let (w, r) = {
        let e = emu.lock().unwrap();
        (e.term.columns() as u32, e.term.screen_lines() as u32)
    };
    c.request_pty(false, "xterm-256color", w, r, 0, 0, &[]).await?;
    if h.tmux {
        c.exec(true, ssh::TMUX).await?;
    } else {
        c.request_shell(true).await?;
    }
    *ready = true;
    set(State::Ready);
    loop {
        tokio::select! {
            cmd = rx.recv() => match cmd {
                None | Some(Cmd::Close) => {
                    s.disconnect(Disconnect::ByApplication, "", "").await.ok();
                    return Ok(true);
                }
                Some(Cmd::Data(d)) => c.data(&d[..]).await?,
                Some(Cmd::Resize(w, r)) => c.window_change(w as u32, r as u32, 0, 0).await?,
                Some(Cmd::Retry) => {}
            },
            m = c.wait() => match m {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    {
                        let mut g = emu.lock().unwrap();
                        let Emu { term, parser } = &mut *g;
                        parser.advance(term, &data);
                    }
                    ctx.request_repaint();
                    // XTVERSION: alacritty không trả lời, tmux chờ
                    if data.windows(4).any(|w| w == b"\x1b[>q") || data.windows(5).any(|w| w == b"\x1b[>0q") {
                        c.data(&b"\x1bP>|KICK Terminal\x1b\\"[..]).await?;
                    }
                }
                Some(ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } | ChannelMsg::Close) => return Ok(false),
                Some(_) => {}
                None => anyhow::bail!(tr("đứt kết nối", "connection dropped")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let none = Modifiers::NONE;
        assert_eq!(key_bytes(Key::C, Modifiers::CTRL, false), Some(vec![3]));
        assert_eq!(key_bytes(Key::ArrowUp, none, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(key_bytes(Key::ArrowUp, none, true), Some(b"\x1bOA".to_vec()));
        assert_eq!(key_bytes(Key::ArrowLeft, Modifiers::CTRL, true), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(key_bytes(Key::Enter, Modifiers::SHIFT, false), Some(b"\x1b\r".to_vec()));
        assert_eq!(key_bytes(Key::A, none, false), None);
        assert_eq!(indexed(196), Color32::from_rgb(255, 0, 0));
        assert_eq!(indexed(232), Color32::from_gray(8));
        assert_eq!(mouse_seq(TermMode::SGR_MOUSE, 64, 4, 2, true), b"\x1b[<64;5;3M".to_vec());
    }

    // Chạy giao diện thật với chuột giả, không cần máy chủ
    struct Bench {
        ctx: Context,
        s: Session,
        rx: UnboundedReceiver<Cmd>,
        time: f64,
    }

    impl Bench {
        fn new(text: &str) -> Self {
            let (tx, rx) = unbounded_channel();
            let extra = Arc::new(Mutex::new(Extra::default()));
            let term = Term::new(Config::default(), &Size(100, 30), Listener { tx: tx.clone(), extra: extra.clone() });
            let emu = Arc::new(Mutex::new(Emu { term, parser: Processor::new() }));
            let s = Session { name: "t".into(), at: ("t".into(), 22), emu, tx, state: Arc::new(Mutex::new(State::Ready)), extra, size: (100, 30), wheel: 0.0, raw: false, picked: None, id: Id::unique("t"), files: None, show_files: false, seen: State::Ready, since: None };
            let ctx = Context::default();
            install(&ctx, 0);
            let mut b = Bench { ctx, s, rx, time: 0.0 };
            b.frame(vec![], Modifiers::NONE);
            b.feed(text);
            b
        }

        fn feed(&mut self, text: &str) {
            let mut g = self.s.emu.lock().unwrap();
            let Emu { term, parser } = &mut *g;
            parser.advance(term, text.as_bytes());
        }

        fn frame(&mut self, mut events: Vec<Event>, modifiers: Modifiers) -> Vec<OutputCommand> {
            self.time += 0.02;
            events.insert(0, Event::ModifiersChanged(modifiers));
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0));
            let input = RawInput { screen_rect: Some(rect), time: Some(self.time), events, ..Default::default() };
            let s = &mut self.s;
            let mut out = self.ctx.clone().run_ui(input, |ui| s.show(ui, rect));
            out.textures_delta.clear();
            out.platform_output.commands
        }

        fn at(&self, col: usize, row: usize) -> Pos2 {
            let w = self.s.extra.lock().unwrap().win;
            let cw = self.ctx.fonts_mut(|f| f.layout_no_wrap("M".repeat(100), FontId::monospace(FONT), FG).size().x / 100.0);
            pos2(PAD + (col as f32 + 0.3) * cw, PAD + (row as f32 + 0.5) * w.3 as f32)
        }

        fn button(&mut self, p: Pos2, pressed: bool, m: Modifiers) -> Vec<OutputCommand> {
            self.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: m }], m)
        }

        fn click(&mut self, p: Pos2, m: Modifiers) -> Vec<OutputCommand> {
            self.frame(vec![Event::PointerMoved(p)], m);
            self.button(p, true, m);
            self.button(p, false, m)
        }

        fn drag(&mut self, a: Pos2, b: Pos2, m: Modifiers) {
            self.button(a, true, m);
            for i in 1..=4 {
                self.frame(vec![Event::PointerMoved(a + (b - a) * (i as f32 / 4.0))], m);
            }
            self.button(b, false, m);
        }

        fn picked(&self) -> Option<String> {
            self.s.emu.lock().unwrap().term.selection_to_string()
        }

        fn sent(&mut self) -> String {
            let mut out = vec![];
            while let Ok(c) = self.rx.try_recv() {
                if let Cmd::Data(d) = c {
                    out.extend(d);
                }
            }
            String::from_utf8(out).unwrap()
        }
    }

    // tmux bật chuột: 1002 (kéo) + 1006 (SGR)
    const MOUSE: &str = "\x1b[?1002h\x1b[?1006h";

    #[test]
    fn drag_selects_even_with_mouse_app() {
        let mut b = Bench::new(&format!("{MOUSE}xin chao ban\r\ndong hai"));
        b.sent();
        b.drag(b.at(4, 0), b.at(8, 0), Modifiers::NONE);
        assert_eq!(b.picked().as_deref(), Some("chao"));
        assert_eq!(b.sent(), "", "kéo không gửi sang máy chủ");
        // Máy chủ in thêm chỗ khác thì giữ, chữ đang bôi bị đổi thì bỏ
        b.feed("\x1b[10;1Hkhac");
        b.frame(vec![], Modifiers::NONE);
        assert_eq!(b.picked().as_deref(), Some("chao"));
        b.feed("\x1b[1;1Hmot hai ba bon");
        b.frame(vec![], Modifiers::NONE);
        assert_eq!(b.picked(), None);
        b.drag(b.at(0, 1), b.at(4, 1), Modifiers::NONE);
        assert_eq!(b.picked().as_deref(), Some("dong"));
        // Bấm một cái: bỏ bôi đen, app trong terminal nhận cú bấm
        b.time += 1.0;
        b.click(b.at(2, 1), Modifiers::NONE);
        assert_eq!(b.picked(), None);
        assert_eq!(b.sent(), "\x1b[<0;3;2M\x1b[<0;3;2m");
    }

    #[test]
    fn alt_drag_goes_to_app() {
        let mut b = Bench::new(&format!("{MOUSE}xin chao ban"));
        b.sent();
        b.drag(b.at(0, 0), b.at(8, 0), Modifiers::ALT);
        let s = b.sent();
        assert!(s.starts_with("\x1b[<0;1;1M\x1b[<32;") && s.ends_with("\x1b[<0;9;1m"), "{s:?}");
        assert_eq!(b.picked(), None);
    }

    #[test]
    fn double_and_triple_click() {
        let mut b = Bench::new("xin chao ban\r\n");
        let p = b.at(5, 0);
        b.click(p, Modifiers::NONE);
        b.click(p, Modifiers::NONE);
        assert_eq!(b.picked().as_deref(), Some("chao"));
        b.click(p, Modifiers::NONE);
        assert_eq!(b.picked().as_deref(), Some("xin chao ban\n"));
    }

    #[test]
    fn ctrl_click_opens_link() {
        let long = format!("https://kick.vn/{}", "a".repeat(200));
        let mut b = Bench::new(&format!("{MOUSE}xem (https://sonbeat.io.vn/kick-terminal/). nhe\r\n{long}\r\n\x1b]8;;https://kick.vn/osc\x1b\\bam day\x1b]8;;\x1b\\ \x1b]8;;file:///etc/passwd\x1b\\xau\x1b]8;;\x1b\\"));
        b.sent();
        let open = |c: Vec<OutputCommand>| c.into_iter().find_map(|c| if let OutputCommand::OpenUrl(u) = c { Some(u.url) } else { None });
        let key = Modifiers::COMMAND;
        assert_eq!(open(b.click(b.at(10, 0), key)).as_deref(), Some("https://sonbeat.io.vn/kick-terminal/"));
        assert_eq!(open(b.click(b.at(1, 0), key)), None);
        assert_eq!(open(b.click(b.at(43, 0), key)), None, "dấu câu sau link");
        assert_eq!(open(b.click(b.at(10, 2), key)), Some(long), "link dài xuống dòng");
        let row = 1 + 216usize.div_ceil(b.s.size.0);
        assert_eq!(open(b.click(b.at(2, row), key)).as_deref(), Some("https://kick.vn/osc"));
        assert_eq!(open(b.click(b.at(9, row), key)), None, "chỉ mở link web");
        assert_eq!(b.sent(), "", "Ctrl + bấm không gửi sang máy chủ");
        b.time += 1.0;
        assert_eq!(open(b.click(b.at(10, 0), Modifiers::NONE)), None);
    }
}
