//! Debug builds only: switches that put the start area's screens in states a development
//! build can't reach by itself (it is never an installed copy, so it never has an update), for
//! side-by-side comparisons with the React UI. Release builds ignore every one of them.
//!
//!   HANGAR_TEST_UPDATE=available   installed copy with a new release waiting (canned notes)
//!                     =installed   installed copy, up to date; "Check for updates" runs the
//!                                  real check (latest.json on GitHub), never installs
//!                     =portable    a portable copy (with this build's canned notes)
//!   HANGAR_TEST_CURRENT=<version>  the version the fake status reports (default 0.9.2)
//!   HANGAR_TEST_INSTALL=fail | indeterminate | installing | <percent>
//!                                  how "Restart and update" plays out (it is simulated:
//!                                  nothing is downloaded or installed); default: a 9 MB
//!                                  download, then "Installing", and it stays there
//!   HANGAR_TEST_JOBS=1 | done      two running jobs (a cancellable clone, a fetch); `done`:
//!                                  they finish 1.2 s after the start
//!   HANGAR_TEST_OPEN=...           open a dialog or act after the start (see open_dialog)
//!   HANGAR_TEST_SCREEN=blocker | error | splash   EnvBlocker, StartError, or stay on Splash

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;

use crate::shell::Ctx;
use crate::ui::{App, UpdateApi, UpdateInfo, UpdatePhase, UpdateStatus};

/// An env switch, only in debug builds.
pub fn var(name: &str) -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

pub const NEW_NOTES: &str = "## Highlights
- **Workspace switcher**: search every workspace from the top bar, and pick one with the arrow keys and `Enter`.
- Faster start: the project list shows before git status has loaded, even in workspaces with hundreds of repositories.
- New `hangar --workspace <folder>` launch argument, used by the jump list.

### Fixes
- Pulling a branch whose upstream was deleted no longer shows an empty error.
- The update dialog keeps its place while it downloads.

Thanks for the reports!";

pub const CURRENT_NOTES: &str = "## What's new
- Release notes now show in **Settings › About**.
- Fixed a crash when a workspace folder was renamed while Hangar was open.";

/// The fake update status of HANGAR_TEST_UPDATE (None = the real one).
pub fn update_status() -> Option<UpdateStatus> {
    let scene = var("HANGAR_TEST_UPDATE")?;
    let current = var("HANGAR_TEST_CURRENT").unwrap_or_else(|| "0.9.2".into());
    let available = UpdateInfo { version: "0.10.0".into(), notes: NEW_NOTES.into(), date: "2026-11-20T10:00:00Z".into() };
    Some(match scene.as_str() {
        "available" => UpdateStatus {
            current: current.into(),
            current_notes: CURRENT_NOTES.into(),
            current_date: "2026-10-30T10:00:00Z".into(),
            installed: true,
            has_available: true,
            available,
        },
        "installed" => UpdateStatus { current: current.into(), installed: true, ..Default::default() },
        _ => UpdateStatus {
            current: current.into(),
            current_notes: CURRENT_NOTES.into(),
            current_date: "2026-10-30T10:00:00Z".into(),
            installed: false,
            ..Default::default()
        },
    })
}

/// Test mode: the real check (latest.json on GitHub) for a copy of `current`, never an install.
pub fn real_check(ctx: &Rc<Ctx>, current: String, done: impl FnOnce(Result<Option<hangar_core::updates::UpdateInfo>, String>) + 'static) {
    let up = std::sync::Arc::new(hangar_core::updates::Updater::new(current));
    ctx.bridge.run(move |_h| async move { up.check().await.map_err(|e| e.to_string()) }, done);
}

/// "Restart and update" in test mode: plays the download and install out on the dialog.
pub fn simulate_install(app: &crate::ui::AppWindow) {
    let api = app.global::<UpdateApi>();
    let how = var("HANGAR_TEST_INSTALL").unwrap_or_default();
    match how.as_str() {
        "installing" => {
            api.set_phase(UpdatePhase::Installing);
            return;
        }
        "indeterminate" => return,
        "fail" => {
            let weak = app.as_weak();
            slint::Timer::single_shot(Duration::from_millis(1200), move || {
                if let Some(app) = weak.upgrade() {
                    let api = app.global::<UpdateApi>();
                    api.set_error("Couldn't download the update: the connection was reset (simulated by HANGAR_TEST_INSTALL=fail).".into());
                    api.set_phase(UpdatePhase::Ask);
                }
            });
            return;
        }
        _ => {}
    }
    let stop_at: f32 = how.parse::<f32>().ok().map(|p| p.clamp(0.0, 100.0) / 100.0).unwrap_or(1.0);
    let total = 9_437_184f32;
    api.set_total(total);
    api.set_done(0.0);
    tick(app.as_weak(), total, stop_at);
}

/// One step of the simulated download (80 ms, 1/40 of it).
fn tick(weak: slint::Weak<crate::ui::AppWindow>, total: f32, stop_at: f32) {
    slint::Timer::single_shot(Duration::from_millis(80), move || {
        let Some(app) = weak.upgrade() else { return };
        let api = app.global::<UpdateApi>();
        if api.get_phase() != UpdatePhase::Downloading {
            return;
        }
        let next = (api.get_done() + total / 40.0).min(total * stop_at);
        api.set_done(next);
        if next < total * stop_at {
            tick(weak, total, stop_at);
        } else if stop_at >= 1.0 {
            api.set_phase(UpdatePhase::Installing);
        }
    });
}

/// HANGAR_TEST_JOBS: two running jobs, as a clone and a fetch would register them
/// (`=done`: both finish 1.2 s after the start).
pub fn start_jobs(ctx: &Rc<Ctx>) {
    let Some(how) = var("HANGAR_TEST_JOBS") else { return };
    let jobs = ctx.jobs.clone();
    let clone_job: Rc<RefCell<Option<crate::jobs::JobGuard>>> = Rc::default();
    let cancel = {
        let clone_job = clone_job.clone();
        move || {
            // The backend stops at its next step and cleans up; that takes a moment.
            let clone_job = clone_job.clone();
            slint::Timer::single_shot(Duration::from_millis(1500), move || {
                clone_job.borrow_mut().take();
            });
        }
    };
    *clone_job.borrow_mut() = Some(jobs.start("Cloning octo-org/hello-world", Some(Box::new(cancel))));
    let fetch = jobs.start("Fetching Main", None);
    if how == "done" {
        slint::Timer::single_shot(Duration::from_millis(1200), move || {
            clone_job.borrow_mut().take();
            drop(fetch);
        });
    } else {
        // Leaked on purpose: the fetch "runs" until the window closes.
        std::mem::forget(fetch);
    }
}

/// HANGAR_TEST_SCREEN=blocker | error | splash: the start screens a working machine never shows
/// (or only for a moment).
pub fn screen(ctx: &Rc<Ctx>) {
    let Some(which) = var("HANGAR_TEST_SCREEN") else { return };
    let c = Rc::downgrade(ctx);
    slint::Timer::single_shot(Duration::from_millis(300), move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let g = app.global::<App>();
        if which == "blocker" {
            let tool = |name: &str, required: bool, note: &str| crate::ui::Tool { name: name.into(), found: false, path: "".into(), required, note: note.into() };
            g.set_env(crate::ui::Environment {
                ready: false,
                tools: crate::convert::model(vec![
                    tool("Credential store", true, "Windows Credential Manager isn't available, so Hangar can't keep your GitHub sign-in."),
                    tool("VS Code", false, "Optional."),
                ]),
            });
            g.set_route(crate::ui::Route::EnvBlocker);
        } else if which == "splash" {
            g.set_route(crate::ui::Route::Splash);
        } else if which == "error" {
            g.set_boot_error(r"Couldn't read C:\Users\Someone\AppData\Roaming\io.hangar.desktop\settings.json: The process cannot access the file because it is being used by another process. (os error 32)".into());
            g.set_route(crate::ui::Route::StartError);
        }
    });
}

/// HANGAR_TEST_OPEN: open a dialog once the window is up.
///   update, update-install (and press "Restart and update"), close, setup:<folder>,
///   consider:<folder> (the landing page's setup card), about (Settings > About),
///   about-installed (with the installed release's notes), about-check (press "Check for updates")
pub fn open_dialog(ctx: &Rc<Ctx>) {
    let Some(what) = var("HANGAR_TEST_OPEN") else { return };
    let c = Rc::downgrade(ctx);
    slint::Timer::single_shot(Duration::from_millis(400), move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let g = app.global::<App>();
        match what.as_str() {
            "update" => g.invoke_open_update_dialog(),
            "update-install" => {
                g.invoke_open_update_dialog();
                app.global::<UpdateApi>().invoke_install();
            }
            "close" => ctx.request_close(),
            // Settings > About (it resets its state when it mounts, so act a moment later)
            "about" | "about-installed" | "about-check" => {
                g.invoke_open_settings("about".into());
                let weak = app.as_weak();
                let what = what.clone();
                slint::Timer::single_shot(Duration::from_millis(150), move || {
                    let Some(app) = weak.upgrade() else { return };
                    let api = app.global::<crate::ui::AboutApi>();
                    match what.as_str() {
                        "about-installed" => api.set_shown("installed".into()),
                        "about-check" => api.invoke_check(),
                        _ => {}
                    }
                });
            }
            _ => {
                if let Some(path) = what.strip_prefix("setup:") {
                    let insp = ctx.hangar().inspect_folder(path);
                    g.invoke_open_setup(path.into(), insp.entry_count as i32);
                } else if let Some(path) = what.strip_prefix("consider:") {
                    super::picker::consider(&ctx, path.to_string());
                }
            }
        }
    });
}
