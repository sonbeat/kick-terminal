use crate::theme::*;
use eframe::egui::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Ghost,
    Danger,
}

pub fn button(ui: &mut Ui, label: &str, kind: Kind) -> Response {
    button_w(ui, label, kind, 0.0)
}

pub fn button_w(ui: &mut Ui, label: &str, kind: Kind, min_w: f32) -> Response {
    let font = semibold(13.5);
    let g = ui.painter().layout_no_wrap(label.into(), font.clone(), pal().text);
    let (r, resp) = ui.allocate_exact_size(vec2((g.size().x + 32.0).max(min_w), 40.0), Sense::click());
    let h = resp.hovered();
    let t = hot(h);
    let (a, b, border, text) = match kind {
        Kind::Primary => (pal().accent, pal().accent_hover, Color32::TRANSPARENT, pal().on_accent),
        Kind::Ghost => (Color32::TRANSPARENT, pal().hover, pal().outline, pal().text),
        Kind::Danger => (pal().danger, pal().danger_hover, Color32::TRANSPARENT, Color32::WHITE),
    };
    ui.painter().rect(r, 8, a.lerp_to_gamma(b, t), Stroke::new(1.0, border), StrokeKind::Inside);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, font, text);
    if h {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// Nút "Đăng nhập bằng Google" theo mẫu chính chủ (nền trắng, logo G 4 màu)
pub fn google_button(ui: &mut Ui, w: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
    let p = ui.painter();
    p.rect(r, 20, if resp.hovered() { hex(0xf1f3f4) } else { Color32::WHITE }, Stroke::new(1.0, hex(0x747775)), StrokeKind::Inside);
    let font = medium(14.5);
    let g = p.layout_no_wrap(tr("Đăng nhập bằng Google", "Sign in with Google").into(), font, hex(0x1f1f1f));
    let x = r.center().x - (20.0 + 12.0 + g.size().x) / 2.0;
    let logo = Rect::from_min_size(pos2(x, r.center().y - 10.0), vec2(20.0, 20.0));
    Image::new(include_image!("../assets/google-g.svg")).fit_to_exact_size(logo.size()).paint_at(ui, logo);
    ui.painter().galley(pos2(logo.right() + 12.0, r.center().y - g.size().y / 2.0), g, hex(0x1f1f1f));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

pub fn chip(ui: &mut Ui, label: &str) -> Response {
    let font = regular(13.5);
    let g = ui.painter().layout_no_wrap(label.into(), font, pal().text);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 34.0), Sense::click());
    let t = hot(resp.hovered());
    ui.painter().rect(r, 17, pal().hover.gamma_multiply(t), Stroke::new(1.0, pal().outline), StrokeKind::Inside);
    ui.painter().galley(r.center() - g.size() / 2.0, g, pal().text);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

pub fn icon_button(ui: &mut Ui, icon: &str, size: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6, pal().hover);
    }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, icon, regular(16.0), if resp.hovered() { pal().text } else { pal().text_soft });
    resp
}

pub fn label(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).font(medium(12.5)).color(pal().text_soft));
    ui.add_space(4.0);
}

/// Ô nhập theo khung KICK: nền field, viền sáng accent khi focus
pub fn field(ui: &mut Ui, value: &mut String, hint: &str, password: bool) -> Response {
    field_w(ui, value, hint, password, ui.available_width())
}

pub fn field_w(ui: &mut Ui, value: &mut String, hint: &str, password: bool, w: f32) -> Response {
    let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    let bg = ui.painter().add(Shape::Noop);
    let te = TextEdit::singleline(value)
        .password(password)
        .hint_text(RichText::new(hint).color(pal().muted))
        .frame(Frame::NONE)
        .font(regular(14.0))
        .text_color(pal().text)
        .align(Align2::LEFT_CENTER)
        .desired_width(w - 24.0);
    let resp = ui.put(r.shrink2(vec2(12.0, 0.0)), te);
    let border = if resp.has_focus() { pal().accent } else if resp.hovered() { pal().outline } else { pal().field_border };
    ui.painter().set(bg, Shape::rect_filled(r, 8, pal().field));
    ui.painter().rect_stroke(r, 8, Stroke::new(1.0, border), StrokeKind::Inside);
    resp
}

pub fn area(ui: &mut Ui, value: &mut String, hint: &str, rows: usize, mono: bool) -> Response {
    Frame::new().fill(pal().field).stroke(Stroke::new(1.0, pal().field_border)).corner_radius(8).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.add(
            TextEdit::multiline(value)
                .hint_text(RichText::new(hint).color(pal().muted))
                .frame(Frame::NONE)
                .font(if mono { FontId::monospace(12.5) } else { regular(14.0) })
                .text_color(pal().text)
                .desired_rows(rows)
                .desired_width(f32::INFINITY),
        )
    })
    .inner
}

/// Ô khoá sửa được, có nút sao chép
pub fn key_area(ui: &mut Ui, title: &str, value: &mut String, hint: &str, rows: usize) -> bool {
    let mut copied = false;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(medium(12.5)).color(pal().text_soft));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !value.is_empty() && icon_button(ui, egui_phosphor::regular::COPY, 28.0).clicked() {
                ui.ctx().copy_text(value.clone());
                copied = true;
            }
        });
    });
    Frame::new().fill(pal().field).stroke(Stroke::new(1.0, pal().field_border)).corner_radius(8).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ScrollArea::vertical().id_salt(title).max_height(rows as f32 * 17.0).show(ui, |ui| {
            let te = TextEdit::multiline(value).hint_text(RichText::new(hint).color(pal().muted)).frame(Frame::NONE);
            ui.add(te.font(FontId::monospace(12.5)).text_color(pal().text).desired_rows(rows).desired_width(f32::INFINITY))
        });
    });
    copied
}

/// Checkbox tự vẽ: dấu tích tròn
pub fn check(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let g = ui.painter().layout_no_wrap(text.into(), regular(14.0), pal().text);
    let (r, resp) = ui.allocate_exact_size(vec2(30.0 + g.size().x, 28.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let c = pos2(r.left() + 10.0, r.center().y);
    if *on {
        ui.painter().circle_filled(c, 10.0, pal().accent);
        ui.painter().text(c, Align2::CENTER_CENTER, egui_phosphor::regular::CHECK, regular(13.0), pal().on_accent);
    } else {
        ui.painter().circle_stroke(c, 9.5, Stroke::new(1.0, if resp.hovered() { pal().accent } else { pal().field_border }));
    }
    ui.painter().galley(pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, pal().text);
    resp
}

/// Chọn 1 trong vài lựa chọn ngắn
pub fn pills(ui: &mut Ui, options: &[&str], selected: &mut usize) -> bool {
    let mut changed = false;
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    ui.painter().rect(r, 8, pal().field, Stroke::new(1.0, pal().field_border), StrokeKind::Inside);
    let pw = (w - 6.0) / options.len() as f32;
    let pill = |x: f32| Rect::from_min_size(pos2(r.left() + 3.0 + x * pw, r.top() + 3.0), vec2(pw, 34.0));
    let x = *selected as f32;
    for (i, o) in options.iter().enumerate() {
        let resp = ui.interact(pill(i as f32), ui.scope_id().with(("pill", i, *o)), Sense::click());
        if resp.hovered() && *selected != i {
            ui.painter().rect_filled(pill(i as f32), 6, pal().hover);
        }
    }
    let sr = pill(x);
    ui.painter().add(epaint::Shadow { offset: [0, 1], blur: 6, spread: 0, color: Color32::from_black_alpha(90) }.as_shape(sr, 6));
    ui.painter().rect(sr, 6, pal().accent, Stroke::new(1.0, pal().accent_hover), StrokeKind::Inside);
    for (i, o) in options.iter().enumerate() {
        let pr = pill(i as f32);
        let resp = ui.interact(pr, ui.scope_id().with(("pill", i, *o)), Sense::click());
        let sel = *selected == i;
        let on = (x - i as f32).abs() < 0.5;
        ui.painter().text(pr.center(), Align2::CENTER_CENTER, *o, if on { semibold(13.0) } else { medium(13.0) }, if on { pal().on_accent } else { pal().text_soft });
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() && !sel {
            *selected = i;
            changed = true;
        }
    }
    changed
}

/// Bỏ dấu, chữ thường, bỏ khoảng trắng — tìm kiếm dễ dãi
pub fn fold(s: &str) -> String {
    const FROM: &str = "àáạảãâầấậẩẫăằắặẳẵèéẹẻẽêềếệểễìíịỉĩòóọỏõôồốộổỗơờớợởỡùúụủũưừứựửữỳýỵỷỹđ";
    const TO: &str = "aaaaaaaaaaaaaaaaaeeeeeeeeeeeiiiiiooooooooooooooooouuuuuuuuuuuyyyyyd";
    s.to_lowercase().chars().filter(|c| !c.is_whitespace()).map(|c| FROM.chars().position(|f| f == c).and_then(|i| TO.chars().nth(i)).unwrap_or(c)).collect()
}

#[derive(Clone, Default)]
struct SelState {
    open: bool,
    search: String,
    scroll: f32,
    focus: bool,
}

const ROW: f32 = 32.0;
const MAX_ROWS: usize = 6;

/// Select tự vẽ (port từ KICK DAW): >6 lựa chọn thì có ô tìm, Enter chọn kết quả đầu
pub fn select(ui: &mut Ui, id: Id, options: &[String], selected: Option<usize>, placeholder: &str) -> Option<usize> {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let ctx = ui.ctx().clone();
    let mut st: SelState = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let p = ui.painter();
    p.rect(r, 8, pal().field, Stroke::new(1.0, if resp.hovered() || st.open { pal().accent } else { pal().field_border }), StrokeKind::Inside);
    let font = regular(14.0);
    let (label, color) = match selected.and_then(|i| options.get(i)) {
        Some(s) => (s.as_str(), pal().text),
        None => (placeholder, pal().muted),
    };
    p.text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, fit(p, label, &font, r.width() - 40.0), font, color);
    p.text(pos2(r.right() - 16.0, r.center().y), Align2::CENTER_CENTER, egui_phosphor::regular::CARET_DOWN, regular(13.0), pal().text_soft);
    if resp.clicked() {
        st = SelState { open: !st.open, focus: true, ..Default::default() };
    }
    let mut picked = None;
    if st.open {
        let searchable = options.len() > MAX_ROWS;
        let q = fold(&st.search);
        let hits: Vec<usize> = (0..options.len()).filter(|&i| q.is_empty() || fold(&options[i]).contains(&q)).collect();
        let search_h = if searchable { 42.0 } else { 0.0 };
        let list_h = hits.len().clamp(1, MAX_ROWS) as f32 * ROW;
        let mut pr = Rect::from_min_size(pos2(r.left(), r.bottom() + 4.0), vec2(r.width(), search_h + list_h + 8.0));
        let screen = ctx.content_rect();
        if pr.bottom() > screen.bottom() - 8.0 {
            pr = pr.translate(vec2(0.0, r.top() - 4.0 - pr.bottom()));
        }
        Area::new(id.with("popup")).order(Order::Tooltip).fixed_pos(pr.min).show(&ctx, |ui| {
            ui.allocate_rect(pr, Sense::click());
            let p = ui.painter().clone();
            p.rect(pr, 8, pal().surface, Stroke::new(1.0, pal().outline), StrokeKind::Inside);
            if searchable {
                let sr = Rect::from_min_size(pr.min + vec2(6.0, 6.0), vec2(pr.width() - 12.0, 32.0));
                p.rect(sr, 6, pal().field, Stroke::new(1.0, pal().field_border), StrokeKind::Inside);
                let te = ui.put(sr.shrink2(vec2(8.0, 0.0)), TextEdit::singleline(&mut st.search).hint_text(RichText::new(tr("Tìm…", "Search…")).color(pal().muted)).frame(Frame::NONE).font(regular(14.0)).align(Align2::LEFT_CENTER));
                if std::mem::take(&mut st.focus) {
                    te.request_focus();
                }
                if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    picked = hits.first().copied();
                }
            }
            let list = Rect::from_min_size(pr.min + vec2(4.0, 4.0 + search_h), vec2(pr.width() - 8.0, list_h));
            if ui.rect_contains_pointer(list) {
                st.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
            }
            st.scroll = st.scroll.clamp(0.0, (hits.len() as f32 * ROW - list_h).max(0.0));
            let lp = p.with_clip_rect(list);
            if hits.is_empty() {
                lp.text(pos2(list.left() + 10.0, list.center().y), Align2::LEFT_CENTER, tr("Không có", "Nothing"), regular(14.0), pal().muted);
            }
            for (k, &i) in hits.iter().enumerate() {
                let row = Rect::from_min_size(pos2(list.left(), list.top() + k as f32 * ROW - st.scroll), vec2(list.width(), ROW));
                if row.bottom() < list.top() || row.top() > list.bottom() {
                    continue;
                }
                let rr = ui.interact(row.intersect(list), id.with(("opt", i)), Sense::click());
                let sel = selected == Some(i);
                if sel {
                    lp.rect_filled(row.shrink(1.0), 5, pal().accent_bg);
                } else if rr.hovered() {
                    lp.rect_filled(row.shrink(1.0), 5, pal().hover);
                }
                let f = regular(14.0);
                lp.text(pos2(row.left() + 10.0, row.center().y), Align2::LEFT_CENTER, fit(&lp, &options[i], &f, row.width() - 20.0), f, if sel { pal().accent_soft } else { pal().text });
                if rr.clicked() {
                    picked = Some(i);
                }
            }
        });
        let (pressed, at) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.interact_pos()));
        let esc = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if picked.is_some() || esc || (pressed && at.is_some_and(|a| !pr.contains(a) && !r.contains(a))) {
            st.open = false;
            ctx.memory_mut(|m| m.stop_text_input());
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, st));
    picked
}

/// Hộp xác nhận thay confirm(): nút đỏ cho việc nguy hiểm, gõ lại tên nếu `typed`
pub struct Confirm<A> {
    pub title: String,
    pub body: String,
    pub ok: &'static str,
    pub danger: bool,
    pub typed: Option<String>,
    pub input: String,
    pub then: A,
}

impl<A> Confirm<A> {
    pub fn new(title: impl Into<String>, body: impl Into<String>, ok: &'static str, then: A) -> Self {
        Confirm { title: title.into(), body: body.into(), ok, danger: true, typed: None, input: String::new(), then }
    }

    pub fn typed(mut self, name: &str) -> Self {
        self.typed = Some(name.into());
        self
    }

    /// Some(true) = đồng ý, Some(false) = huỷ
    pub fn show(&mut self, ctx: &Context) -> Option<bool> {
        let screen = ctx.content_rect();
        let mut out = None;
        Area::new(Id::unique("confirm")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            if ui.allocate_rect(screen, Sense::click()).clicked() {
                out = Some(false);
            }
            ui.painter().rect_filled(screen, 0, SCRIM);
            let w = 460.0;
            let body = ui.painter().layout(self.body.clone(), regular(14.0), pal().text_soft, w - 92.0);
            let extra = if self.typed.is_some() { 56.0 } else { 0.0 };
            let m = Rect::from_center_size(screen.center(), vec2(w, 144.0 + body.size().y + extra));
            ui.interact(m, Id::unique("confirm_body"), Sense::click());
            let p = ui.painter();
            p.add(epaint::Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(120) }.as_shape(m, 14));
            p.rect(m, 14, pal().dialog, Stroke::new(1.0, pal().outline), StrokeKind::Inside);
            let tone = if self.danger { pal().danger } else { pal().accent };
            let ic = m.min + vec2(42.0, 46.0);
            p.circle_filled(ic, 17.0, tone.gamma_multiply(0.2));
            p.text(ic, Align2::CENTER_CENTER, egui_phosphor::regular::WARNING, regular(18.0), tone);
            p.text(pos2(m.left() + 72.0, m.top() + 44.0), Align2::LEFT_CENTER, &self.title, semibold(16.0), pal().text);
            p.galley(pos2(m.left() + 72.0, m.top() + 64.0), body.clone(), pal().text_soft);
            let ok_enabled = self.typed.as_ref().is_none_or(|t| *t == self.input);
            if let Some(t) = &self.typed {
                let fr = Rect::from_min_size(pos2(m.left() + 72.0, m.top() + 76.0 + body.size().y), vec2(w - 92.0, 40.0));
                let mut child = ui.new_child(UiBuilder::new().max_rect(fr));
                field(&mut child, &mut self.input, t, false).request_focus();
            }
            let mut child = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(m.left() + 20.0, m.bottom() - 58.0), m.right_bottom() - vec2(20.0, 20.0))).layout(Layout::right_to_left(Align::Center)));
            let ok = button(&mut child, self.ok, if self.danger { Kind::Danger } else { Kind::Primary });
            if ok.clicked() && ok_enabled {
                out = Some(true);
            }
            if button(&mut child, tr("Huỷ", "Cancel"), Kind::Ghost).clicked() {
                out = Some(false);
            }
            if !ok_enabled {
                child.painter().rect_filled(ok.rect, 8, pal().dialog.gamma_multiply(0.6));
            }
        });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            out = Some(false);
        } else if ctx.input(|i| i.key_pressed(Key::Enter)) && self.typed.as_ref().is_none_or(|t| *t == self.input) {
            out = Some(true);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fold_bo_dau() {
        assert_eq!(super::fold("Máy Chủ  Đà Nẵng"), "maychudanang");
    }
}
