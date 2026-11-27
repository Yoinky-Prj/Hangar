//! Tauri's side of windows and launches: opening, showing and focusing
//! webview windows, the second-launch handoff, and the two commands the UI
//! calls. What each window is for lives in `hangar_core::launch::Windows`.

use hangar_core::launch::{parse, window_title, Intent, Launch, Windows};
use hangar_core::Hangar;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State, WebviewWindow, WebviewWindowBuilder};

/// Gives the window Hangar's taskbar identity (see `hangar_core::jumplist`).
/// Call on the main thread before the window is shown.
pub fn tag_window(w: &WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = w.hwnd() {
        hangar_core::jumplist::tag_window(hwnd.0 as isize);
    }
    #[cfg(not(windows))]
    let _ = w;
}

/// Shows a window even if its UI never asks to be shown (it starts hidden so
/// it never flashes white).
pub fn show_fallback(w: WebviewWindow) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if !w.is_visible().unwrap_or(true) {
            let _ = w.show();
        }
    });
}

fn bring_forward(w: &WebviewWindow) {
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
}

/// A new window like the first one, cascaded by Windows instead of centered.
pub fn open_window(app: &AppHandle, intent: Intent) -> tauri::Result<()> {
    let st = app.state::<Windows>();
    let label = st.next_label();
    st.set_intent(&label, intent);
    let mut cfg = app.config().app.windows.first().cloned().unwrap_or_default();
    cfg.label = label;
    cfg.center = false;
    cfg.x = None;
    cfg.y = None;
    let w = WebviewWindowBuilder::from_config(app, &cfg)?.build()?;
    let tagged = w.clone();
    let _ = app.run_on_main_thread(move || {
        tag_window(&tagged);
        crate::resize::smooth(&tagged);
    });
    show_fallback(w);
    Ok(())
}

/// A second `hangar.exe` was started while Hangar is running.
pub fn second_launch(app: &AppHandle, argv: Vec<String>) {
    // Starting Hangar again is a natural moment to look for an update.
    app.state::<Arc<Hangar>>().check_for_update_soon();
    let launch = parse(argv.get(1..).unwrap_or_default());
    let app = app.clone();
    // Off the callback's thread: building a webview from inside it can stall.
    std::thread::spawn(move || {
        let st = app.state::<Windows>();
        let existing = match &launch {
            Launch::Workspace(p) => st.window_showing(p),
            Launch::Default => st.last_focused().or_else(|| app.webview_windows().keys().next().cloned()),
            Launch::NewWindow => None,
        };
        if let Some(w) = existing.and_then(|l| app.get_webview_window(&l)) {
            bring_forward(&w);
            return;
        }
        if let Err(e) = open_window(&app, Intent::from_launch(launch)) {
            eprintln!("Couldn't open a window: {e}");
        }
    });
}

/// What this window was opened for. Not consumed: the UI may start twice
/// (dev mode, a reload) and should land in the same place.
#[tauri::command]
pub fn launch_intent(window: WebviewWindow, state: State<'_, Windows>) -> Intent {
    state.intent(window.label())
}

/// The UI reports which workspace it shows (None: the start screen), so a
/// jump-list click can focus that window, and the title names it.
#[tauri::command]
pub fn set_window_workspace(window: WebviewWindow, state: State<'_, Windows>, path: Option<String>, name: Option<String>) {
    state.set_showing(window.label(), path);
    let _ = window.set_title(&window_title(name.as_deref()));
}
