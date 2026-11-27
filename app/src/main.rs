//! Hangar, Slint edition. See README.md for the crate layout.
//!
//!   hangar                      the app (reopens the last workspace)
//!   hangar --workspace <folder> open that workspace (jump list)
//!   hangar --new-window         the start screen
//!   hangar --gallery[=light|dark]   the widget gallery (both themes side by side by default)
//!   --theme light|dark          pin the colours (also HANGAR_THEME); default: follow Windows
//!
//! Environment: HANGAR_RENDERER=software|femtovg (software by default), HANGAR_IDENTIFIER
//! (settings / sign-in identity; debug builds default to io.hangar.desktop.slint-dev so they
//! never touch the real settings).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod areas;
// APIs for the phase-1 areas: parts are unused until they're ported.
#[allow(dead_code)]
mod bridge;
#[allow(dead_code)]
mod convert;
#[cfg(windows)]
mod frame;
mod gallery;
#[allow(dead_code)]
mod jobs;
mod platform;
mod shell;
mod theme;
mod ui;

use std::sync::Arc;

use hangar_core::{Hangar, Paths, jumplist, launch, updates};
use slint::ComponentHandle;

/// Where settings and the GitHub sign-in live. Release builds use the real ones (the Tauri
/// app's), debug builds their own, so development never touches them.
fn paths() -> (Paths, bool) {
    if let Ok(id) = std::env::var("HANGAR_IDENTIFIER")
        && !id.trim().is_empty()
    {
        let standard = id.trim() == "io.hangar.desktop";
        return (Paths::for_identifier(id.trim()), standard);
    }
    if cfg!(debug_assertions) { (Paths::for_identifier("io.hangar.desktop.slint-dev"), false) } else { (Paths::standard(), true) }
}

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // First: finish an update that just ran (--after-update <pid>).
    updates::finish_update();

    // --theme / HANGAR_THEME
    let pin = args
        .iter()
        .position(|a| a == "--theme")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| std::env::var("HANGAR_THEME").ok())
        .and_then(|s| theme::parse_pin(&s));
    theme::set_pin(pin);

    // HANGAR_RENDERER=software | femtovg. Software is the default: it presents through GDI,
    // which Windows keeps in step with the window while resizing.
    let renderer = std::env::var("HANGAR_RENDERER").unwrap_or_else(|_| "software".into());
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name(renderer).select()?;

    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime");

    if let Some(g) = args.iter().find(|a| a.starts_with("--gallery")) {
        let which = g.strip_prefix("--gallery=").unwrap_or("");
        return gallery::run(which);
    }

    let (paths, standard) = paths();
    if standard {
        // Before any window exists: Hangar's taskbar app ID.
        jumplist::init_process();
    }
    let hangar = Arc::new(Hangar::new(paths, env!("CARGO_PKG_VERSION"), bridge::event_sink()));
    // TODO(phase 2): single-instance handoff (a second launch passes its arguments to this
    // process and exits; then check_for_update_soon()). See crates/hangar-core README.
    hangar.enable_long_paths();
    let windows = Arc::new(launch::Windows::default());
    windows.set_intent("main", launch::Intent::from_launch(launch::parse(&args)));
    if standard {
        jumplist::repair_shortcuts();
        jumplist::refresh(hangar.get_settings().workspaces);
    }
    hangar.watch_for_updates(runtime.handle().clone());

    let app = ui::AppWindow::new()?;
    let bridge = bridge::Bridge::new(hangar, runtime.handle().clone());

    let weak = app.as_weak();
    theme::follow(&app, move |look| {
        if let Some(app) = weak.upgrade() {
            let t = app.global::<ui::Theme>();
            t.set_dark(look.dark);
            t.set_reduce_motion(look.reduce_motion);
        }
    });
    #[cfg(windows)]
    frame::install(&app, move |hwnd| {
        if standard {
            jumplist::tag_window(hwnd as isize);
        }
    });

    let ctx = shell::install(&app, bridge, windows, "main");
    areas::install(&ctx);
    shell::boot(&ctx);

    app.run()?;
    drop(ctx);
    runtime.shutdown_background();
    Ok(())
}
