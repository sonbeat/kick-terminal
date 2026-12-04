use eframe::egui::*;
use std::sync::Arc;

pub const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

// Token KICK dark, cùng bảng với KICK DAW
pub const APP_BG: Color32 = hex(0x131313);
pub const WORKSPACE: Color32 = hex(0x161616);
pub const SURFACE: Color32 = hex(0x1d1d1d);
pub const DIALOG: Color32 = hex(0x171717);
pub const HOVER: Color32 = hex(0x232323);
pub const FIELD: Color32 = hex(0x272727);
pub const FIELD_BORDER: Color32 = hex(0x404040);
pub const BORDER: Color32 = hex(0x2b2b2b);
pub const OUTLINE: Color32 = hex(0x3a3a3a);
pub const ACCENT: Color32 = hex(0x7c6dff);
pub const ACCENT_HOVER: Color32 = hex(0x8d80ff);
pub const ACCENT_SOFT: Color32 = hex(0xb8adff);
pub const ACCENT_BG: Color32 = hex(0x291f3b);
pub const ON_ACCENT: Color32 = Color32::BLACK;
pub const DANGER: Color32 = hex(0xe5484d);
pub const DANGER_HOVER: Color32 = hex(0xf0595e);
pub const OK: Color32 = hex(0x59d685);
pub const WARN: Color32 = hex(0xf0c674);
pub const TEXT: Color32 = hex(0xfefefe);
pub const TEXT_SOFT: Color32 = hex(0xb4b4b4);
pub const MUTED: Color32 = hex(0x919191);
pub const SCRIM: Color32 = Color32::from_black_alpha(140);

pub fn install(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let fonts: [(&str, &'static [u8]); 5] = [
        ("regular", include_bytes!("../assets/GoogleSansFlex-Regular.ttf")),
        ("medium", include_bytes!("../assets/GoogleSansFlex-Medium.ttf")),
        ("semibold", include_bytes!("../assets/GoogleSansFlex-SemiBold.ttf")),
        ("mono", include_bytes!("../assets/JetBrainsMono-Regular.ttf")),
        ("mono-bold", include_bytes!("../assets/JetBrainsMono-Bold.ttf")),
    ];
    for (name, bytes) in fonts {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    let default = f.families[&FontFamily::Proportional].clone();
    // Ký tự lạ (braille, ⏺, ✻...) lấy từ font hệ thống
    let mut extra = vec![];
    for path in ["C:/Windows/Fonts/seguisym.ttf", "C:/Windows/Fonts/seguiemj.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf"] {
        if let Ok(b) = std::fs::read(path) {
            f.font_data.insert(path.into(), Arc::new(FontData::from_owned(b)));
            extra.push(path.to_string());
        }
    }
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    let chain = |first: &str| [vec![first.to_string(), "phosphor".into()], default.clone(), extra.clone()].concat();
    for name in ["regular", "medium", "semibold", "mono-bold"] {
        let fam = if name == "regular" { FontFamily::Proportional } else { FontFamily::Name(name.into()) };
        f.families.insert(fam, chain(name));
    }
    f.families.insert(FontFamily::Monospace, chain("mono"));
    ctx.set_fonts(f);
    egui_extras::install_image_loaders(ctx);

    ctx.all_styles_mut(|s| {
        s.text_styles.insert(TextStyle::Body, regular(14.0));
        s.text_styles.insert(TextStyle::Button, regular(14.0));
        s.text_styles.insert(TextStyle::Small, regular(12.0));
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.menu_margin = Margin::same(6);
        let v = &mut s.visuals;
        *v = Visuals::dark();
        v.panel_fill = APP_BG;
        v.window_fill = SURFACE;
        v.window_stroke = Stroke::new(1.0, OUTLINE);
        v.extreme_bg_color = FIELD;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.6);
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.weak_bg_fill = HOVER;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.open.weak_bg_fill = HOVER;
        v.widgets.active.weak_bg_fill = OUTLINE;
    });
}

/// Logo chữ KICK, cao `h`
pub fn logo(ui: &Ui, center: Pos2, h: f32, color: Color32) {
    let r = Rect::from_center_size(center, vec2(h * 1320.0 / 582.0, h));
    Image::new(include_image!("../../assets/kick-w.svg")).tint(color).fit_to_exact_size(r.size()).paint_at(ui, r);
}

pub fn regular(s: f32) -> FontId {
    FontId::proportional(s)
}

pub fn medium(s: f32) -> FontId {
    FontId::new(s, FontFamily::Name("medium".into()))
}

pub fn semibold(s: f32) -> FontId {
    FontId::new(s, FontFamily::Name("semibold".into()))
}

/// `text` cắt "…" cho vừa `max_w`
pub fn fit(p: &Painter, text: &str, font: &FontId, max_w: f32) -> String {
    let width = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if width(text) <= max_w {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let s = format!("{}…", chars.iter().collect::<String>().trim_end());
        if width(&s) <= max_w {
            return s;
        }
    }
    "…".into()
}
