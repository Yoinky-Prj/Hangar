//! Frameless window with native behaviour on Windows 11.
//!
//! Slint's `no-frame` gives us winit's undecorated window, which keeps the
//! WS_CAPTION | WS_THICKFRAME styles (shadow, snap, min/max animations) but
//! has no resize border at all. This swaps in a window procedure that:
//! - WM_NCCALCSIZE: keeps the invisible resize borders left, right and
//!   bottom (outside the visible window, like the Tauri app), drops the
//!   caption, and clamps a maximized window to the monitor's work area;
//! - WM_NCHITTEST: returns resize handles for those borders and a thin band
//!   along the top, and HTCAPTION for the empty parts of the title bar (the
//!   `Caption` global: its height and the x ranges of its controls) so Windows
//!   does dragging, double-click-to-maximize, Aero Snap and the system menu;
//! - WM_GETMINMAXINFO: adds the borders to winit's minimum size;
//! - WM_SIZE / WM_ACTIVATE: tell the UI whether the window is maximized
//!   (restore glyph) and active.

use std::cell::{Cell, RefCell};
use std::mem::zeroed;

use slint::{ComponentHandle, Model};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::ui::{App, AppWindow, Caption};

thread_local! {
    static UI: RefCell<Option<slint::Weak<AppWindow>>> = const { RefCell::new(None) };
    static PREV: Cell<WNDPROC> = const { Cell::new(None) };
}

/// Make `app`'s window frameless with native resizing; `ready` gets the HWND.
pub fn install(app: &AppWindow, ready: impl FnOnce(HWND) + 'static) {
    UI.with(|u| *u.borrow_mut() = Some(app.as_weak()));
    crate::platform::with_hwnd(app, move |hwnd| {
        unsafe { attach(hwnd) };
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

unsafe fn work_area(hwnd: HWND) -> RECT {
    unsafe {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    }
}

unsafe fn attach(hwnd: HWND) {
    unsafe {
        // winit sized the whole window to the requested inner size; remember it.
        let mut client: RECT = zeroed();
        GetClientRect(hwnd, &mut client);
        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wndproc as *const () as isize);
        PREV.set(std::mem::transmute::<isize, WNDPROC>(prev));

        // Grow it by the invisible borders and centre it on its monitor's work area.
        let (fx, fy) = frame(hwnd);
        let (w, h) = (client.right + 2 * fx, client.bottom + fy);
        let work = work_area(hwnd);
        let x = work.left + ((work.right - work.left) - w) / 2;
        let y = work.top + ((work.bottom - work.top) - client.bottom) / 2;
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y.max(work.top), w, h, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn with_ui<T>(f: impl FnOnce(&AppWindow) -> T) -> Option<T> {
    UI.with(|u| u.borrow().as_ref().and_then(|w| w.upgrade()).map(|app| f(&app)))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCALCSIZE if wp != 0 => {
                let params = &mut *(lp as *mut NCCALCSIZE_PARAMS);
                let r = &mut params.rgrc[0];
                if IsZoomed(hwnd) != 0 {
                    let mut mi: MONITORINFO = zeroed();
                    mi.cbSize = size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                        *r = mi.rcWork;
                    }
                } else {
                    let (fx, fy) = frame(hwnd);
                    r.left += fx;
                    r.right -= fx;
                    r.bottom -= fy;
                }
                return 0;
            }
            WM_NCHITTEST => return hit_test(hwnd, lp),
            WM_GETMINMAXINFO => {
                let res = CallWindowProcW(PREV.get(), hwnd, msg, wp, lp);
                let mmi = &mut *(lp as *mut MINMAXINFO);
                if mmi.ptMinTrackSize.x > 0 {
                    let (fx, fy) = frame(hwnd);
                    mmi.ptMinTrackSize.x += 2 * fx;
                    mmi.ptMinTrackSize.y += fy;
                }
                return res;
            }
            WM_SIZE if wp == SIZE_MAXIMIZED as usize || wp == SIZE_RESTORED as usize => {
                let maximized = wp == SIZE_MAXIMIZED as usize;
                with_ui(|app| app.global::<App>().set_win_maximized(maximized));
            }
            WM_ACTIVATE => {
                let active = (wp & 0xffff) as u32 != WA_INACTIVE;
                with_ui(|app| app.global::<App>().set_win_active(active));
            }
            _ => {}
        }
        CallWindowProcW(PREV.get(), hwnd, msg, wp, lp)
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
                return (if (top && l) || (left && t) {
                    HTTOPLEFT
                } else if (top && r) || (right && t) {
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
        let caption = with_ui(|app| {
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
