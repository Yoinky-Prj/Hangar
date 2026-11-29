//! Hangar, Slint edition. See README.md for the crate layout.
//!
//! The whole app is this library: [`run`] is what `main` does. src/main.rs is the exe, which
//! calls it.
//!
//!   hangar                      the app (reopens the last workspace)
//!   hangar --workspace <folder> open that workspace (jump list)
//!   hangar --new-window         the start screen
//!   hangar --after-update <pid> started by the installer's update: wait for the old copy first
//!   hangar --gallery[=light|dark]   the widget gallery (both themes side by side by default;
//!                                   debug builds, or release builds with HANGAR_GALLERY=1)
//!   --theme light|dark          pin the colours (also HANGAR_THEME); default: follow Windows
//!
//! One process: a second launch hands its arguments to the running copy (which focuses or
//! opens a window) and exits; see src/instance.rs and src/windows.rs.
//!
//! Environment: HANGAR_RENDERER=software|femtovg (software by default), HANGAR_IDENTIFIER
//! (settings / sign-in identity; debug builds default to io.hangar.desktop.slint-dev so they
//! never touch the real settings).

mod areas;
// APIs for the phase-1 areas: parts are unused until they're ported.
#[allow(dead_code)]
mod bridge;
#[allow(dead_code)]
mod convert;
#[cfg(any(debug_assertions, feature = "drive"))]
mod drive;
#[cfg(windows)]
mod frame;
#[cfg(any(debug_assertions, feature = "framelog"))]
mod framelog;
#[cfg(hangar_gallery)]
mod gallery;
mod instance;
#[allow(dead_code)]
mod jobs;
mod legacy;
mod platform;
mod shell;
mod theme;
mod windows;

use std::sync::Arc;

use hangar_core::{Hangar, Paths, jumplist, launch, updates};
// The generated UI (the hangar-ui crate in ui/): `ui::AppWindow`, `ui::ProjectEntry`...
use hangar_ui as ui;

/// Hangar's identifier: where settings and the GitHub sign-in live, and the single-instance
/// lock's name. Release builds use the real one (the Tauri app's), debug builds their own,
/// so development never touches it. Returns it with whether it is the real one.
fn identifier() -> (String, bool) {
    const REAL: &str = "io.hangar.desktop";
    if let Ok(id) = std::env::var("HANGAR_IDENTIFIER")
        && !id.trim().is_empty()
    {
        let id = id.trim().to_string();
        let standard = id == REAL;
        return (id, standard);
    }
    if cfg!(debug_assertions) { ("io.hangar.desktop.slint-dev".into(), false) } else { (REAL.into(), true) }
}

/// Optional parts of the app, handed to [`run`]. It has no fields yet; each one will be
/// something the app does without when it isn't given.
#[derive(Default)]
#[non_exhaustive]
pub struct Extensions {}

/// Runs Hangar until its last window closes: everything `main` does, from the process's
/// arguments on. Call it once, on the main thread.
///
/// What only an exe can carry stays outside: the `windows_subsystem` attribute (src/main.rs),
/// and the icon and version resource (build.rs).
pub fn run(extensions: Extensions) -> Result<(), slint::PlatformError> {
    let (id, standard) = identifier();
    // Before anything else: the log file, and every panic written to it. A release build has
    // no console, and a panic ends it at once.
    hangar_core::logfile::init(&Paths::for_identifier(&id), env!("CARGO_PKG_VERSION"));
    let result = start(extensions, id, standard);
    if let Err(e) = &result {
        hangar_core::logfile::note(format!("Hangar stopped: {e}"));
    }
    result
}

fn start(_extensions: Extensions, id: String, standard: bool) -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // First: finish an update that just ran (--after-update <pid>): wait for the old copy,
    // which still holds the single-instance lock, and delete its exe.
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
    // (femtovg only in builds with the `opengl` feature; otherwise software.)
    let renderer = std::env::var("HANGAR_RENDERER").unwrap_or_else(|_| "software".into());
    if slint::BackendSelector::new().backend_name("winit".into()).renderer_name(renderer).select().is_err() {
        slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into()).select()?;
    }

    #[cfg(hangar_gallery)]
    if let Some(g) = args.iter().find(|a| a.starts_with("--gallery")) {
        let which = g.strip_prefix("--gallery=").unwrap_or("");
        return gallery::run(which);
    }

    // A second launch hands its arguments to the running copy and exits here.
    let instance = instance::acquire(&id, |argv, _cwd| windows::second_launch(argv));

    if standard {
        // Before any window exists: Hangar's taskbar app ID.
        jumplist::init_process();
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime");
    let hangar = Arc::new(Hangar::new(Paths::for_identifier(&id), env!("CARGO_PKG_VERSION"), bridge::event_sink()));
    {
        // The Tauri version's WebView2 profile (after an update from it, its WebView2 may
        // still be closing).
        let id = id.clone();
        std::thread::spawn(move || legacy::remove_webview2_data(&id));
    }
    // Before any git work: let the built-in git handle long paths.
    hangar.enable_long_paths();
    if standard {
        jumplist::repair_shortcuts();
        jumplist::refresh(hangar.get_settings().workspaces);
    }
    hangar.watch_for_updates(runtime.handle().clone());

    windows::init(bridge::Bridge::new(hangar, runtime.handle().clone()), Arc::new(launch::Windows::default()), standard);
    // Jump-list launches: `--workspace <path>` or `--new-window`.
    windows::open("main", launch::Intent::from_launch(launch::parse(&args)))?;
    slint::run_event_loop()?;

    windows::shutdown();
    drop(instance);
    runtime.shutdown_background();
    Ok(())
}
