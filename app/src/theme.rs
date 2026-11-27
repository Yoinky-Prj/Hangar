//! Follows Windows' look the way the WebView did with CSS media queries:
//! - "Choose your app mode" (HKCU ...\Themes\Personalize\AppsUseLightTheme) -> `Theme.dark`
//!   (prefers-color-scheme);
//! - "Animation effects" (SPI_GETCLIENTAREAANIMATION) -> `Theme.reduce-motion`
//!   (prefers-reduced-motion).
//!
//! Both are read at start and again whenever Windows broadcasts WM_SETTINGCHANGE, so the UI
//! switches live. `HANGAR_THEME=light|dark` (or `--theme`) pins the colours for testing.

use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemLook {
    pub dark: bool,
    pub reduce_motion: bool,
}

/// A pinned theme from `--theme` / `HANGAR_THEME` (None = follow Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    Light,
    Dark,
}

thread_local! {
    static PIN: RefCell<Option<Pin>> = const { RefCell::new(None) };
}

pub fn set_pin(pin: Option<Pin>) {
    PIN.with(|p| *p.borrow_mut() = pin);
}

pub fn parse_pin(s: &str) -> Option<Pin> {
    match s.trim().to_ascii_lowercase().as_str() {
        "light" => Some(Pin::Light),
        "dark" => Some(Pin::Dark),
        _ => None,
    }
}

/// Windows' current settings (with the pin applied to `dark`).
pub fn read() -> SystemLook {
    let mut look = read_system();
    if let Some(pin) = PIN.with(|p| *p.borrow()) {
        look.dark = pin == Pin::Dark;
    }
    look
}

#[cfg(windows)]
fn read_system() -> SystemLook {
    use windows_sys::Win32::Foundation::FALSE;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut light: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut light as *mut u32).cast(), &mut size)
    };
    let dark = ok == 0 && light == 0;

    let mut animate: i32 = 1;
    let got = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut animate as *mut i32).cast(), 0) };
    let reduce_motion = got != FALSE && animate == FALSE;
    SystemLook { dark, reduce_motion }
}

#[cfg(not(windows))]
fn read_system() -> SystemLook {
    SystemLook { dark: false, reduce_motion: false }
}

/// Calls `apply` now and again whenever Windows' app mode or animation setting changes.
/// `app`'s window carries the change (any top-level window gets WM_SETTINGCHANGE).
pub fn follow<T: slint::ComponentHandle + 'static>(app: &T, apply: impl Fn(SystemLook) + 'static) {
    apply(read());
    #[cfg(windows)]
    {
        let apply = std::rc::Rc::new(apply);
        crate::platform::with_hwnd(app, move |hwnd| {
            let apply = apply.clone();
            crate::platform::on_message(hwnd, move |msg, _wp, _lp| {
                use windows_sys::Win32::UI::WindowsAndMessaging::{WM_SETTINGCHANGE, WM_THEMECHANGED};
                if msg == WM_SETTINGCHANGE || msg == WM_THEMECHANGED {
                    apply(read());
                }
            });
        });
    }
}
