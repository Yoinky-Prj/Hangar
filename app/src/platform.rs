//! Small Windows services the UI needs: the window's HWND, watching its messages, the
//! clipboard and the folder picker.

use slint::ComponentHandle;

#[cfg(windows)]
pub use windows_sys::Win32::Foundation::HWND;
#[cfg(not(windows))]
pub type HWND = *mut core::ffi::c_void;

/// Calls `f` with the window's HWND once the native window exists (on the UI thread).
pub fn with_hwnd<T: ComponentHandle + 'static>(app: &T, f: impl FnOnce(HWND) + 'static) {
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let weak = app.as_weak();
    slint::spawn_local(async move {
        let Some(app) = weak.upgrade() else { return };
        let Ok(win) = app.window().winit_window().await else { return };
        let Ok(handle) = win.window_handle() else { return };
        if let RawWindowHandle::Win32(h) = handle.as_raw() {
            f(h.hwnd.get() as HWND);
        }
    })
    .expect("event loop");
}

/// Watch a window's messages (after every other handler). Uses a comctl32 subclass, so it
/// coexists with src/frame.rs's window procedure.
#[cfg(windows)]
pub fn on_message(hwnd: HWND, f: impl Fn(u32, usize, isize) + 'static) {
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

    type Cb = Box<dyn Fn(u32, usize, isize)>;
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, data: usize) -> LRESULT {
        let res = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
        let cb = unsafe { &*(data as *const Cb) };
        cb(msg, wp, lp);
        res
    }
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    let data: *mut Cb = Box::into_raw(Box::new(Box::new(f)));
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        SetWindowSubclass(hwnd, Some(proc), id, data as usize);
    }
}

/// Put text on the clipboard (navigator.clipboard.writeText).
#[cfg(windows)]
pub fn copy_text(text: &str) -> bool {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let bytes = wide.len() * 2;
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let mut ok = false;
        if !mem.is_null() {
            let ptr = GlobalLock(mem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                GlobalUnlock(mem);
                ok = !SetClipboardData(CF_UNICODETEXT as u32, mem).is_null();
            }
        }
        CloseClipboard();
        ok
    }
}

#[cfg(not(windows))]
pub fn copy_text(_text: &str) -> bool {
    false
}

/// An HWND as a raw-window-handle parent for rfd.
struct Parent(isize);

impl slint::winit_030::winit::raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<slint::winit_030::winit::raw_window_handle::WindowHandle<'_>, slint::winit_030::winit::raw_window_handle::HandleError> {
        use slint::winit_030::winit::raw_window_handle::{RawWindowHandle, Win32WindowHandle, WindowHandle};
        let h = Win32WindowHandle::new(std::num::NonZeroIsize::new(self.0).ok_or(slint::winit_030::winit::raw_window_handle::HandleError::Unavailable)?);
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(h)) })
    }
}

impl slint::winit_030::winit::raw_window_handle::HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<slint::winit_030::winit::raw_window_handle::DisplayHandle<'_>, slint::winit_030::winit::raw_window_handle::HandleError> {
        Ok(slint::winit_030::winit::raw_window_handle::DisplayHandle::windows())
    }
}

/// The native "choose a folder" dialog (tauri-plugin-dialog `open({ directory: true })`),
/// owned by `app`'s window. Runs on a worker thread; `done` gets the folder (None when
/// cancelled) on the UI thread.
pub fn pick_folder<T: ComponentHandle + 'static>(bridge: &crate::bridge::Bridge, app: &T, title: &str, done: impl FnOnce(Option<String>) + 'static) {
    let title = title.to_string();
    let bridge = bridge.clone();
    with_hwnd(app, move |hwnd| {
        let parent = hwnd as isize;
        bridge.background(
            move || {
                rfd::FileDialog::new().set_title(&title).set_parent(&Parent(parent)).pick_folder().map(|p| p.to_string_lossy().into_owned())
            },
            done,
        );
    });
}
