// Nút phóng to tự vẽ khai báo là HTMAXBUTTON để Windows 11 hiện Snap Layouts
#[cfg(windows)]
mod win {
    use eframe::egui::Context;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    static CTX: OnceLock<Context> = OnceLock::new();
    static HOVER: AtomicBool = AtomicBool::new(false);

    pub fn hovered() -> bool {
        HOVER.load(Relaxed)
    }

    pub fn install(cc: &eframe::CreationContext) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(h) = cc.window_handle() else { return };
        let RawWindowHandle::Win32(h) = h.as_raw() else { return };
        CTX.set(cc.egui_ctx.clone()).ok();
        unsafe { SetWindowSubclass(h.hwnd.get() as HWND, Some(proc_), 1, 0) };
    }

    fn set_hover(on: bool) {
        if HOVER.swap(on, Relaxed) != on
            && let Some(c) = CTX.get()
        {
            c.request_repaint();
        }
    }

    // Khớp ô nút giữa trong title_bar: rộng 46, cao 40, cách mép phải 46
    unsafe fn on_max(hwnd: HWND, lp: LPARAM) -> bool {
        let mut p = POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 };
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe {
            ScreenToClient(hwnd, &mut p);
            GetClientRect(hwnd, &mut rc);
            let s = GetDpiForWindow(hwnd) as f32 / 96.0;
            let (bw, th) = ((46.0 * s) as i32, (40.0 * s) as i32);
            let top = if IsZoomed(hwnd) != 0 { 0 } else { (5.0 * s) as i32 };
            p.y >= top && p.y < th && p.x >= rc.right - 2 * bw && p.x < rc.right - bw
        }
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
        let max = wp == HTMAXBUTTON as WPARAM;
        unsafe {
            match msg {
                WM_NCHITTEST => {
                    let r = DefSubclassProc(hwnd, msg, wp, lp);
                    if r == HTCLIENT as LRESULT && on_max(hwnd, lp) { HTMAXBUTTON as LRESULT } else { r }
                }
                WM_NCMOUSEMOVE => {
                    set_hover(max);
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: hwnd, dwHoverTime: 0 };
                    TrackMouseEvent(&mut t);
                    DefSubclassProc(hwnd, msg, wp, lp)
                }
                WM_NCMOUSELEAVE | WM_MOUSEMOVE => {
                    set_hover(false);
                    DefSubclassProc(hwnd, msg, wp, lp)
                }
                WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if max => 0,
                WM_NCLBUTTONUP if max => {
                    ShowWindow(hwnd, if IsZoomed(hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE });
                    0
                }
                _ => DefSubclassProc(hwnd, msg, wp, lp),
            }
        }
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
pub fn hovered() -> bool {
    false
}

#[cfg(not(windows))]
pub fn install(_: &eframe::CreationContext) {}
