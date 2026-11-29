//! The process's windows, as Tauri's webview windows were (src-tauri `launch.rs`): the first
//! one ("main", centred), more for jump-list launches and `--new-window` ("w1", "w2", ...,
//! cascaded by Windows), each with its own UI state, jobs and close guard; and what a second
//! `hangar.exe` asks for (src/instance.rs hands its arguments here). The process ends when
//! the last window closes.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use hangar_core::launch::{self, Intent, Launch};
use slint::ComponentHandle;

use crate::bridge::Bridge;
use crate::shell::Ctx;
use crate::ui::AppWindow;

/// What every window shares.
struct Process {
    bridge: Bridge,
    windows: Arc<launch::Windows>,
    /// The real identifier: windows get Hangar's taskbar identity.
    standard: bool,
}

struct Open {
    label: String,
    app: AppWindow,
    // Kept alive here: the areas hold only weak references to it.
    #[allow(dead_code)]
    ctx: Rc<Ctx>,
}

thread_local! {
    static PROCESS: RefCell<Option<Rc<Process>>> = const { RefCell::new(None) };
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

fn process() -> Rc<Process> {
    PROCESS.with(|p| p.borrow().clone()).expect("windows::init first")
}

/// Call once, before the first `open`.
pub fn init(bridge: Bridge, windows: Arc<launch::Windows>, standard: bool) {
    PROCESS.with(|p| *p.borrow_mut() = Some(Rc::new(Process { bridge, windows, standard })));
}

/// Open a window for `intent` and show it. "main" is the first window.
pub fn open(label: &str, intent: Intent) -> Result<(), slint::PlatformError> {
    let p = process();
    p.windows.set_intent(label, intent);
    let app = AppWindow::new()?;

    let weak = app.as_weak();
    crate::theme::follow(&app, move |look| {
        if let Some(app) = weak.upgrade() {
            let t = app.global::<crate::ui::Theme>();
            t.set_dark(look.dark);
            t.set_reduce_motion(look.reduce_motion);
        }
    });
    #[cfg(windows)]
    {
        let (standard, windows, l) = (p.standard, p.windows.clone(), label.to_string());
        crate::frame::install(&app, label == "main", move |hwnd| {
            if standard {
                hangar_core::jumplist::tag_window(hwnd as isize);
            }
            // Tauri's WindowEvent::Focused(true): a plain second launch brings back the
            // window used last.
            crate::platform::on_message(hwnd, move |msg, wp, _| {
                use windows_sys::Win32::UI::WindowsAndMessaging::{WA_INACTIVE, WM_ACTIVATE};
                if msg == WM_ACTIVATE && (wp & 0xffff) as u32 != WA_INACTIVE {
                    windows.focused(&l);
                }
            });
        });
    }

    let ctx = crate::shell::install(&app, p.bridge.clone(), p.windows.clone(), label);
    crate::areas::install(&ctx);
    #[cfg(any(debug_assertions, feature = "drive"))]
    crate::drive::install(&ctx);
    crate::shell::boot(&ctx);
    // The previous run ended in a panic: say so once, in the first window of this one.
    if label == "main" && hangar_core::logfile::take_crash().is_some() {
        let mut log = hangar_core::logfile::path().map(|p| p.display().to_string()).unwrap_or_default();
        // Shorter, and still a path Explorer's address bar takes.
        if let Some(rest) = std::env::var("APPDATA").ok().filter(|a| !a.is_empty()).and_then(|a| log.strip_prefix(&a).map(String::from)) {
            log = format!("%APPDATA%{rest}");
        }
        ctx.toast(crate::shell::ToastKind::Error, format!("Hangar closed unexpectedly last time. What happened is in {log}"));
    }
    app.show()?;
    p.windows.focused(label);
    OPEN.with(|o| o.borrow_mut().push(Open { label: label.to_string(), app, ctx }));
    Ok(())
}

/// Is a window other than `label` open?
pub fn others_open(label: &str) -> bool {
    OPEN.with(|o| o.borrow().iter().any(|w| w.label != label))
}

/// `label` closed (it is hidden already): let it go, and end the process after the last one.
pub fn closed(label: &str) {
    let gone = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let i = o.iter().position(|w| w.label == label)?;
        Some(o.remove(i))
    });
    // Dropped from the event loop, not inside one of its own callbacks.
    if let Some(w) = gone {
        slint::Timer::single_shot(Duration::ZERO, move || drop(w));
    }
    if OPEN.with(|o| o.borrow().is_empty()) {
        let _ = slint::quit_event_loop();
    }
}

/// After the event loop: drop whatever is still open.
pub fn shutdown() {
    let all = OPEN.with(|o| std::mem::take(&mut *o.borrow_mut()));
    drop(all);
}

/// A second `hangar.exe` was started (`argv` with its program path first): focus the window
/// it asks for, or open one (src-tauri `launch::second_launch`).
pub fn second_launch(argv: Vec<String>) {
    let p = process();
    // Starting Hangar again is a natural moment to look for an update.
    p.bridge.hangar.check_for_update_soon();
    let launch = launch::parse(argv.get(1..).unwrap_or_default());
    let existing = match &launch {
        Launch::Workspace(path) => p.windows.window_showing(path),
        Launch::Default => p.windows.last_focused().or_else(|| OPEN.with(|o| o.borrow().first().map(|w| w.label.clone()))),
        Launch::NewWindow => None,
    };
    let app = existing.and_then(|l| OPEN.with(|o| o.borrow().iter().find(|w| w.label == l).map(|w| w.app.clone_strong())));
    if let Some(app) = app {
        bring_forward(&app);
        return;
    }
    let label = p.windows.next_label();
    if let Err(e) = open(&label, Intent::from_launch(launch)) {
        hangar_core::logfile::note(format!("Couldn't open a window: {e}"));
    }
}

/// Unminimize, show and focus (tao's unminimize / show / set_focus; winit's focus_window
/// takes the foreground the same way, and the second launch allowed it).
fn bring_forward(app: &AppWindow) {
    use slint::winit_030::WinitWindowAccessor;
    let w = app.window();
    w.set_minimized(false);
    let _ = app.show();
    w.with_winit_window(|ww| ww.focus_window());
}

