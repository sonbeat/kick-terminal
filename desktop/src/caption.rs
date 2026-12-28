// Giữ khung gốc, bỏ caption; nút phóng to tự vẽ báo HTMAXBUTTON để Windows 11 hiện Snap Layouts
#[cfg(windows)]
mod win {
    use eframe::egui::Context;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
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
        let RawWindowHandle::Win32(w) = h.as_raw() else { return };
        let hwnd = w.hwnd.get() as HWND;
        CTX.set(cc.egui_ctx.clone()).ok();
        unsafe {
            SetWindowSubclass(hwnd, Some(proc_), 1, 0);
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn set_hover(on: bool) {
        if HOVER.swap(on, Relaxed) != on
            && let Some(c) = CTX.get()
        {
            c.request_repaint();
        }
    }

    unsafe fn hit(hwnd: HWND, lp: LPARAM) -> Option<u32> {
        let mut p = POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 };
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let s = unsafe {
            ScreenToClient(hwnd, &mut p);
            GetClientRect(hwnd, &mut r);
            GetDpiForWindow(hwnd) as f32 / 96.0
        };
        let (bw, th) = ((46.0 * s) as i32, (crate::TITLE_H * s) as i32);
        if unsafe { IsZoomed(hwnd) } == 0 && p.y < (5.0 * s) as i32 {
            return Some(HTTOP);
        }
        (p.y < th && p.x >= r.right - 2 * bw && p.x < r.right - bw).then_some(HTMAXBUTTON)
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
        let max = wp == HTMAXBUTTON as WPARAM;
        unsafe {
            match msg {
                WM_NCCALCSIZE if wp != 0 => {
                    let p = lp as *mut NCCALCSIZE_PARAMS;
                    let top = (*p).rgrc[0].top;
                    DefSubclassProc(hwnd, msg, wp, lp);
                    let dpi = GetDpiForWindow(hwnd);
                    let pad = if IsZoomed(hwnd) != 0 { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) } else { 0 };
                    (*p).rgrc[0].top = top + pad;
                    0
                }
                WM_NCHITTEST => {
                    let r = DefSubclassProc(hwnd, msg, wp, lp);
                    if r != HTCLIENT as LRESULT {
                        return r;
                    }
                    hit(hwnd, lp).map_or(r, |h| h as LRESULT)
                }
                // WM_MOUSELEAVE, bản thử bỏ qua
                0x02A3 if std::env::var_os("KICK_TEST_OFFSCREEN").is_some() => 0,
                WM_NCMOUSEMOVE => {
                    set_hover(max);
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
