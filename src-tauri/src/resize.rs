//! Live resizing on Windows. The page is drawn by WebView2 in another process,
//! so while a window edge is dragged the frame moves at once and the page
//! catches up a frame later: an empty strip when growing, a cut-off edge when
//! shrinking. Two things keep that from showing:
//! - after each size step Hangar waits for the compositor (DwmFlush), which
//!   gives the page that frame to keep up with the edge;
//! - whatever is briefly uncovered is painted in Hangar's own background for
//!   the current theme, instead of leftover pixels (wry's container window has
//!   no background of its own).

use std::sync::atomic::{AtomicU32, Ordering};
use tauri::window::Color;

/// Hangar's background (--bg-app in styles/tokens.css) per theme.
fn background(theme: tauri::Theme) -> Color {
    match theme {
        tauri::Theme::Light => Color(0xf3, 0xf5, 0xf8, 0xff),
        _ => Color(0x0f, 0x11, 0x17, 0xff),
    }
}

/// The current background as a Win32 COLORREF (0x00BBGGRR), for painting.
static COLORREF: AtomicU32 = AtomicU32::new(0x0017_110f);

/// Gives the window (and any gap during a resize) the current theme's
/// background. Call at creation and whenever the Windows theme changes.
pub fn match_theme(w: &tauri::WebviewWindow) {
    let c = background(w.theme().unwrap_or(tauri::Theme::Dark));
    COLORREF.store(c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16, Ordering::Relaxed);
    let _ = w.set_background_color(Some(c));
}

/// Call on the main thread for every Hangar window.
pub fn smooth(w: &tauri::WebviewWindow) {
    match_theme(w);
    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        unsafe { imp::install(hwnd) };
    }
}

#[cfg(windows)]
mod imp {
    use super::COLORREF;
    use std::sync::atomic::Ordering;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{COLORREF as Rgb, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::DwmFlush;
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HDC};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW, GetClientRect, WM_ERASEBKGND, WM_SIZE};

    const WINDOW_ID: usize = 0x4841_4e47; // "HANG"
    const CONTAINER_ID: usize = 0x4841_4e48;

    pub unsafe fn install(hwnd: HWND) {
        unsafe {
            // Installed after wry's own subclass, so this runs first.
            let _ = SetWindowSubclass(hwnd, Some(window_proc), WINDOW_ID, 0);
            let _ = EnumChildWindows(Some(hwnd), Some(find_container), LPARAM(0));
        }
    }

    /// Let wry resize the webview, then wait for the next composition so the
    /// page renders at the new size before Windows moves the edge again.
    unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
        unsafe {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            if msg == WM_SIZE {
                let _ = DwmFlush();
            }
            result
        }
    }

    unsafe extern "system" fn find_container(child: HWND, _: LPARAM) -> BOOL {
        unsafe {
            let mut name = [0u16; 32];
            let n = GetClassNameW(child, &mut name) as usize;
            if String::from_utf16_lossy(&name[..n]) == "WRY_WEBVIEW" {
                let _ = SetWindowSubclass(child, Some(container_proc), CONTAINER_ID, 0);
            }
            BOOL(1)
        }
    }

    /// wry's container has no background brush, so area it uncovers while
    /// growing would show leftover pixels; paint it in Hangar's background.
    unsafe extern "system" fn container_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
        unsafe {
            if msg == WM_ERASEBKGND {
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    let brush = CreateSolidBrush(Rgb(COLORREF.load(Ordering::Relaxed)));
                    FillRect(HDC(wparam.0 as *mut _), &rc, brush);
                    let _ = DeleteObject(brush.into());
                    return LRESULT(1);
                }
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }
}
