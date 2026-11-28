//! Frameless window with native behaviour on Windows 11.
//!
//! Slint's `no-frame` gives us winit's undecorated window, which keeps the
//! WS_CAPTION | WS_THICKFRAME styles (shadow, snap, min/max animations) but
//! has no resize border at all. This swaps in a window procedure that:
//! - WM_NCCALCSIZE: keeps the invisible resize borders left, right and
//!   bottom (outside the visible window, like the Tauri app), drops the
//!   caption but keeps a 1 px strip on top on Windows 11 (tao does the same,
//!   so the content sits exactly where the WebView2 did), and clamps a
//!   maximized window to the monitor's work area (less a pixel next to an
//!   auto-hide taskbar, so it can still slide in);
//! - WM_NCHITTEST: returns resize handles for those borders and a thin band
//!   along the top, and HTCAPTION for the empty parts of the title bar (the
//!   `Caption` global: its height and the x ranges of its controls) so Windows
//!   does dragging, double-click-to-maximize, Aero Snap and the system menu;
//! - WM_GETMINMAXINFO: adds the borders to winit's minimum size;
//! - WM_SIZE / WM_ACTIVATE: tell the UI whether the window is maximized
//!   (restore glyph) and active.
//!
//! Every Hangar window has one (src/windows.rs opens them).

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::zeroed;

use slint::{ComponentHandle, Model};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::ui::{App, AppWindow, Caption};

/// Each framed window: its UI and the window procedure this one replaced.
struct Framed {
    ui: slint::Weak<AppWindow>,
    prev: WNDPROC,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<isize, Framed>> = RefCell::new(HashMap::new());
}

/// Make `app`'s window frameless with native resizing; `ready` gets the HWND. `center`: put
/// it in the middle of its monitor's work area (the first window, as Tauri's `center: true`);
/// otherwise it stays where Windows placed it (later windows cascade, as Tauri's do).
pub fn install(app: &AppWindow, center: bool, ready: impl FnOnce(HWND) + 'static) {
    let ui = app.as_weak();
    crate::platform::with_hwnd(app, move |hwnd| {
        unsafe { attach(hwnd, ui, center) };
        ready(hwnd);
    });
}

/// Resize-border thickness (outside the visible window), in physical pixels.
unsafe fn frame(hwnd: HWND) -> (i32, i32) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        (GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + pad, GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + pad)
    }
}

/// The non-client strip kept along the top: on Windows 11 a pixel at 100 % (the scale, rounded),
/// tao's `calculate_insets_for_dpi`; Windows 10 would draw a whole caption for any.
unsafe fn top_inset(hwnd: HWND) -> i32 {
    if !windows_11() {
        return 0;
    }
    (unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0).round() as i32
}

fn windows_11() -> bool {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| {
        let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0".encode_utf16().collect();
        let name: Vec<u16> = "CurrentBuildNumber\0".encode_utf16().collect();
        let mut buf = [0u16; 32];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) } == 0;
        let build = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
        ok && build.trim().parse::<u32>().is_ok_and(|b| b >= 22000)
    })
}

/// Is an auto-hide taskbar on this edge (ABE_*)? A maximized window leaves it a pixel.
unsafe fn autohide_on(edge: u32) -> bool {
    use windows_sys::Win32::UI::Shell::{ABM_GETAUTOHIDEBAR, APPBARDATA, SHAppBarMessage};
    let mut data: APPBARDATA = unsafe { zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.uEdge = edge;
    unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAR, &mut data) != 0 }
}

unsafe fn work_area(hwnd: HWND) -> RECT {
    unsafe {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    }
}

unsafe fn attach(hwnd: HWND, ui: slint::Weak<AppWindow>, center: bool) {
    unsafe {
        // winit sized the whole window to the requested inner size; remember it.
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wndproc as *const () as isize);
        let prev = std::mem::transmute::<isize, WNDPROC>(prev);
        WINDOWS.with(|w| w.borrow_mut().insert(hwnd as isize, Framed { ui, prev }));

        // Grow it by the invisible borders (and centre the first window on its monitor's
        // work area).
        let (fx, fy) = frame(hwnd);
        let (w, h) = (client.right + 2 * fx, client.bottom + fy + top_inset(hwnd));
        if center {
            // As Tauri centres it: by the inner size, so the window sits half the invisible
            // borders right of the middle.
            let work = work_area(hwnd);
            let x = work.left + ((work.right - work.left) - client.right) / 2;
            let y = work.top + ((work.bottom - work.top) - client.bottom) / 2;
            SetWindowPos(hwnd, std::ptr::null_mut(), x, y.max(work.top), w, h, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
        } else {
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, w, h, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// The window procedure `hwnd` had before (winit's).
fn prev(hwnd: HWND) -> WNDPROC {
    WINDOWS.with(|w| w.borrow().get(&(hwnd as isize)).and_then(|f| f.prev))
}

/// Runs `f` with `hwnd`'s UI (not while the registry is borrowed: `f` may send messages).
fn with_ui<T>(hwnd: HWND, f: impl FnOnce(&AppWindow) -> T) -> Option<T> {
    let ui = WINDOWS.with(|w| w.borrow().get(&(hwnd as isize)).map(|f| f.ui.clone()))?;
    ui.upgrade().map(|app| f(&app))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        // HANGAR_FRAMELOG (src/framelog.rs): pointer moves and the frames winit renders on WM_PAINT
        #[cfg(any(debug_assertions, feature = "framelog"))]
        if crate::framelog::on() {
            match msg {
                WM_MOUSEMOVE => crate::framelog::mouse_move(),
                WM_PAINT => {
                    let started = crate::framelog::now();
                    let res = CallWindowProcW(prev(hwnd), hwnd, msg, wp, lp);
                    crate::framelog::painted(started);
                    return res;
                }
                WM_CLOSE | WM_NCDESTROY => crate::framelog::flush(),
                _ => {}
            }
        }
        match msg {
            WM_NCCALCSIZE if wp != 0 => {
                let params = &mut *(lp as *mut NCCALCSIZE_PARAMS);
                let r = &mut params.rgrc[0];
                if IsZoomed(hwnd) != 0 {
                    let mut mi: MONITORINFO = zeroed();
                    mi.cbSize = size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                        use windows_sys::Win32::UI::Shell::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP};
                        let mut work = mi.rcWork;
                        work.bottom -= autohide_on(ABE_BOTTOM) as i32;
                        work.left += autohide_on(ABE_LEFT) as i32;
                        work.top += autohide_on(ABE_TOP) as i32;
                        work.right -= autohide_on(ABE_RIGHT) as i32;
                        *r = work;
                    }
                } else {
                    let (fx, fy) = frame(hwnd);
                    r.left += fx;
                    r.right -= fx;
                    r.bottom -= fy;
                    r.top += top_inset(hwnd);
                }
                return 0;
            }
            WM_NCHITTEST => return hit_test(hwnd, lp),
            WM_GETMINMAXINFO => {
                let res = CallWindowProcW(prev(hwnd), hwnd, msg, wp, lp);
                let mmi = &mut *(lp as *mut MINMAXINFO);
                if mmi.ptMinTrackSize.x > 0 {
                    let (fx, fy) = frame(hwnd);
                    mmi.ptMinTrackSize.x += 2 * fx;
                    mmi.ptMinTrackSize.y += fy + top_inset(hwnd);
                }
                return res;
            }
            WM_SIZE if wp == SIZE_MAXIMIZED as usize || wp == SIZE_RESTORED as usize => {
                let maximized = wp == SIZE_MAXIMIZED as usize;
                with_ui(hwnd, |app| app.global::<App>().set_win_maximized(maximized));
            }
            WM_ACTIVATE => {
                let active = (wp & 0xffff) as u32 != WA_INACTIVE;
                with_ui(hwnd, |app| app.global::<App>().set_win_active(active));
            }
            WM_NCDESTROY => {
                let prev = prev(hwnd);
                WINDOWS.with(|w| w.borrow_mut().remove(&(hwnd as isize)));
                return CallWindowProcW(prev, hwnd, msg, wp, lp);
            }
            _ => {}
        }
        CallWindowProcW(prev(hwnd), hwnd, msg, wp, lp)
    }
}

unsafe fn hit_test(hwnd: HWND, lp: LPARAM) -> LRESULT {
    unsafe {
        let (sx, sy) = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
        let mut origin = POINT { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut origin);
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let (x, y, w, h) = (sx - origin.x, sy - origin.y, client.right, client.bottom);
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;

        if IsZoomed(hwnd) == 0 {
            let corner = (16.0 * scale) as i32;
            let band = (5.0 * scale).round() as i32;
            let (left, right, top, bottom) = (x < 0, x >= w, y < band, y >= h);
            if left || right || top || bottom {
                let (l, r, t, b) = (x < corner, x >= w - corner, y < corner, y >= h - corner);
                // The band along the top is all top edge, corners included (tao's undecorated
                // hit test); the top corners resize diagonally from the invisible side borders,
                // like the bottom ones (DefWindowProc's sizing frame in the Tauri app).
                return (if left && t {
                    HTTOPLEFT
                } else if right && t {
                    HTTOPRIGHT
                } else if (bottom && l) || (left && b) {
                    HTBOTTOMLEFT
                } else if (bottom && r) || (right && b) {
                    HTBOTTOMRIGHT
                } else if top {
                    HTTOP
                } else if bottom {
                    HTBOTTOM
                } else if left {
                    HTLEFT
                } else {
                    HTRIGHT
                }) as LRESULT;
            }
        }

        let (lx, ly) = (x as f32 / scale, y as f32 / scale);
        let caption = with_ui(hwnd, |app| {
            let c = app.global::<Caption>();
            // A dialog or popover covers the bar: nothing in it is the caption then (React's
            // backdrop isn't a drag region either).
            let covered = app.global::<crate::ui::Overlay>().get_popover_open() || crate::shell::dialog_open(app);
            if covered || !(0.0..c.get_height() - 1.0).contains(&ly) {
                return false;
            }
            if lx >= c.get_controls_start() {
                return false;
            }
            !c.get_no_drag().iter().any(|s| lx >= s.start && lx < s.end)
        })
        .unwrap_or(false);
        if caption { HTCAPTION as LRESULT } else { HTCLIENT as LRESULT }
    }
}
