// Thanh tiêu đề gốc Windows (Snap Layouts sẵn), tô trùng màu header
#[cfg(windows)]
mod win {
    use eframe::egui::Color32;
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

    static HWND: AtomicIsize = AtomicIsize::new(0);
    static LAST: AtomicU32 = AtomicU32::new(u32::MAX);

    fn set(attr: i32, v: u32) {
        let h = HWND.load(Relaxed);
        if h != 0 {
            unsafe { DwmSetWindowAttribute(h as _, attr as u32, &v as *const u32 as _, 4) };
        }
    }

    pub fn install(cc: &eframe::CreationContext) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = cc.window_handle()
            && let RawWindowHandle::Win32(w) = h.as_raw()
        {
            HWND.store(w.hwnd.get(), Relaxed);
            set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        }
    }

    pub fn color(c: Color32) {
        let v = c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
        if LAST.swap(v, Relaxed) != v {
            set(DWMWA_CAPTION_COLOR, v);
        }
    }
}
#[cfg(windows)]
pub use win::*;
#[cfg(not(windows))]
pub fn install(_: &eframe::CreationContext) {}
#[cfg(not(windows))]
pub fn color(_: eframe::egui::Color32) {}
