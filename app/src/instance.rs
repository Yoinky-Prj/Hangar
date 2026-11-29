//! One Hangar process: a second `hangar.exe` hands its arguments to the running one and exits
//! (jump-list entries, Start menu, a double-click on the exe).
//!
//! The protocol is tauri-plugin-single-instance 2.5's on Windows, byte for byte, so this exe
//! and the Tauri version recognise each other under the same identifier: a named mutex
//! `<id>-sim` held by the running copy, and a hidden target window (class `<id>-sic`,
//! title `<id>-siw`) that receives the second launch's working directory and
//! arguments in a WM_COPYDATA (`dwData` 1543: cwd and every argument, the program path first,
//! separated by NULs; the older `|`-joined 1542 form is still read). The second copy grants
//! the first the right to come to the front (AllowSetForegroundWindow) before it exits.

use std::cell::RefCell;

/// What the running copy got from a second launch: its arguments (program path first) and
/// working directory.
pub type Handler = Box<dyn Fn(Vec<String>, String)>;

thread_local! {
    static HANDLER: RefCell<Option<std::rc::Rc<Handler>>> = const { RefCell::new(None) };
}

/// Held for the life of the process: the mutex and the target window.
pub struct Lock {
    #[cfg(windows)]
    mutex: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(windows)]
    window: windows_sys::Win32::Foundation::HWND,
}

impl Drop for Lock {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::ReleaseMutex;
            use windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow;
            ReleaseMutex(self.mutex);
            CloseHandle(self.mutex);
            DestroyWindow(self.window);
        }
    }
}

/// Become the running copy for `identifier`, or hand this launch to the one already running
/// and exit the process. Call on the UI thread (the target window gets its messages from the
/// event loop there) before anything else starts; `on_launch` runs on the UI thread, after
/// the second copy has been answered.
#[cfg(windows)]
pub fn acquire(identifier: &str, on_launch: impl Fn(Vec<String>, String) + 'static) -> Lock {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let class = wide(&format!("{identifier}-sic"));
    let title = wide(&format!("{identifier}-siw"));
    let mutex_name = wide(&format!("{identifier}-sim"));
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 1, mutex_name.as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        forward(&class, &title);
        std::process::exit(0);
    }
    HANDLER.with(|h| *h.borrow_mut() = Some(std::rc::Rc::new(Box::new(on_launch))));
    let window = unsafe { create_target(&class, &title) };
    Lock { mutex, window }
}

#[cfg(not(windows))]
pub fn acquire(_identifier: &str, on_launch: impl Fn(Vec<String>, String) + 'static) -> Lock {
    HANDLER.with(|h| *h.borrow_mut() = Some(std::rc::Rc::new(Box::new(on_launch))));
    Lock {}
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Cwd and arguments, NUL-separated (neither can contain a NUL on Windows).
const DATA_NUL: usize = 1543;
/// The plugin's older form: `|`-joined, NUL-terminated.
const DATA_PIPE: usize = 1542;
/// How long the second copy waits for the first to take its arguments.
#[cfg(windows)]
const FORWARD_TIMEOUT_MS: u32 = 10_000;

/// The second copy: find the running one's target window (it may still be starting: retry for
/// a second), let it come to the front, and send it our arguments.
#[cfg(windows)]
fn forward(class: &[u16], title: &[u16]) {
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_NORMAL, SendMessageTimeoutW, WM_COPYDATA};
    unsafe {
        let mut hwnd = std::ptr::null_mut();
        for _ in 0..40 {
            hwnd = FindWindowW(class.as_ptr(), title.as_ptr());
            if !hwnd.is_null() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if hwnd.is_null() {
            hangar_core::logfile::note("Hangar is already running, but its window for a second launch wasn't found.");
            return;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != 0 {
            AllowSetForegroundWindow(pid);
        }
        let mut data = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
        for arg in std::env::args_os() {
            data.push('\0');
            data.push_str(&arg.to_string_lossy());
        }
        let bytes = data.as_bytes();
        let cds = COPYDATASTRUCT { dwData: DATA_NUL, cbData: bytes.len() as u32, lpData: bytes.as_ptr() as *mut _ };
        let sent = SendMessageTimeoutW(hwnd, WM_COPYDATA, 0, &cds as *const _ as isize, SMTO_NORMAL, FORWARD_TIMEOUT_MS, std::ptr::null_mut());
        if sent == 0 {
            hangar_core::logfile::note(format!("Couldn't hand the arguments to the running Hangar within {FORWARD_TIMEOUT_MS} ms."));
        }
    }
}

/// The running copy's target window: never shown (layered, transparent, a tool window so it
/// never reaches the taskbar), but "visible" so it gets its messages, as the plugin's.
#[cfg(windows)]
unsafe fn create_target(class: &[u16], title: &[u16]) -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(target_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_VISIBLE | WS_POPUP) as isize);
        hwnd
    }
}

/// Splits a WM_COPYDATA payload into (cwd, arguments).
fn parse(kind: usize, bytes: &[u8]) -> Option<(String, Vec<String>)> {
    let (sep, bytes) = match kind {
        DATA_NUL => ('\0', bytes),
        // NUL-terminated
        DATA_PIPE => ('|', bytes.split(|b| *b == 0).next().unwrap_or_default()),
        _ => return None,
    };
    let data = String::from_utf8_lossy(bytes);
    let mut parts = data.split(sep);
    let cwd = parts.next().unwrap_or_default().to_string();
    Some((cwd, parts.map(str::to_string).collect()))
}

#[cfg(windows)]
unsafe extern "system" fn target_proc(hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, wp: usize, lp: isize) -> isize {
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DefWindowProcW, WM_COPYDATA};
    if msg != WM_COPYDATA {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
    let bytes = if cds.lpData.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) } };
    let Some((cwd, args)) = parse(cds.dwData, bytes) else { return 1 };
    // Answer the second copy at once (it waits in SendMessageTimeout) and open or focus a
    // window afterwards, from the event loop rather than inside this message.
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(h) = HANDLER.with(|h| h.borrow().clone()) {
            h(args, cwd);
        }
    });
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_payloads() {
        let (cwd, args) = parse(DATA_NUL, "C:\\dir\0C:\\Apps\\hangar.exe\0--workspace\0D:\\A|B".as_bytes()).unwrap();
        assert_eq!(cwd, "C:\\dir");
        assert_eq!(args, ["C:\\Apps\\hangar.exe", "--workspace", "D:\\A|B"]);
        // a trailing NUL is an empty last argument in the new form
        let (_, args) = parse(DATA_NUL, b"C:\\\0x.exe\0").unwrap();
        assert_eq!(args, ["x.exe", ""]);
        let (cwd, args) = parse(DATA_PIPE, b"C:\\dir|x.exe|--new-window\0junk").unwrap();
        assert_eq!(cwd, "C:\\dir");
        assert_eq!(args, ["x.exe", "--new-window"]);
        assert!(parse(7, b"x").is_none());
    }
}
