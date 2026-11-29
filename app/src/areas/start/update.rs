//! Update.tsx: the update state (App.update, kept by the shell; patched here like
//! setAvailable), UpdateDialog (download, install, restart) and the About tab's check.

use std::rc::Rc;

use hangar_core as core;
use slint::ComponentHandle;

use crate::convert;
use crate::shell::Ctx;
use crate::shell::layers::{self, Exit};
use crate::ui::{AboutApi, App, AppWindow, UpdateApi, UpdatePhase};

use super::testing;

const RELEASES_URL: &str = "https://github.com/Yoinky-Prj/Hangar/releases";

/// setAvailable(u): the last check's result on top of the status (React keeps `installed`
/// and the rest as they were).
fn set_available(app: &AppWindow, found: Option<&core::updates::UpdateInfo>) {
    let g = app.global::<App>();
    let mut s = g.get_update();
    s.has_available = found.is_some();
    s.available = found.map(convert::update_info).unwrap_or_default();
    g.set_update(s);
    g.set_update_loaded(true);
}

pub fn install(ctx: &Rc<Ctx>, app: &AppWindow) {
    // Debug test mode: a status a development build can't have (see testing.rs). The shell
    // re-reads the real status on each UpdateAvailable event; keep the fake `installed`.
    if let Some(fake) = testing::update_status() {
        let g = app.global::<App>();
        let installed = fake.installed;
        g.set_update(fake);
        g.set_update_loaded(true);
        let weak = app.as_weak();
        ctx.bridge.on_event(move |e| {
            if matches!(e, core::Event::UpdateAvailable(_))
                && let Some(app) = weak.upgrade()
            {
                let g = app.global::<App>();
                let mut s = g.get_update();
                s.installed = installed;
                g.set_update(s);
            }
        });
    }

    // ---- UpdateDialog ----
    let weak = app.as_weak();
    app.global::<App>().on_open_update_dialog(move || {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<UpdateApi>();
            if api.get_dialog_open() {
                return;
            }
            api.set_phase(UpdatePhase::Ask);
            api.set_done(0.0);
            api.set_total(-1.0);
            api.set_error("".into());
            api.set_dialog_open(true);
            layers::open_modal(&app, &api.get_layers());
        }
    });
    let api = app.global::<UpdateApi>();
    let weak = app.as_weak();
    api.on_close_dialog(move || {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<UpdateApi>();
            if api.get_phase() == UpdatePhase::Ask {
                api.set_dialog_open(false);
                layers::show(&app, &api.get_layers(), false, Exit::Modal);
            }
        }
    });
    // "Still running in this window: …" (jobs.map(j => j.label).join(", "))
    {
        let weak = app.as_weak();
        let jobs = ctx.jobs.clone();
        ctx.jobs.on_change(move || {
            if let Some(app) = weak.upgrade() {
                let labels: Vec<String> = jobs.running().into_iter().map(|(_, l, _)| l).collect();
                app.global::<UpdateApi>().set_running(labels.join(", ").into());
            }
        });
    }
    // UpdateProgress / UpdateInstalling
    let weak = app.as_weak();
    ctx.bridge.on_event(move |e| {
        let Some(app) = weak.upgrade() else { return };
        let api = app.global::<UpdateApi>();
        match e {
            core::Event::UpdateProgress { done, total } => {
                api.set_done(*done as f32);
                api.set_total(if *total > 0 { *total as f32 } else { -1.0 });
                if *total > 0 && done >= total {
                    api.set_phase(UpdatePhase::Installing);
                }
            }
            core::Event::UpdateInstalling => api.set_phase(UpdatePhase::Installing),
            _ => {}
        }
    });
    // Restart and update: on success Hangar exits and the new version starts.
    let c = Rc::downgrade(ctx);
    api.on_install(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let api = app.global::<UpdateApi>();
        if api.get_phase() != UpdatePhase::Ask || !ctx.jobs.is_empty() {
            return;
        }
        api.set_error("".into());
        api.set_phase(UpdatePhase::Downloading);
        if testing::update_status().is_some() {
            // Debug test mode: never downloads or installs anything.
            testing::simulate_install(&app);
            return;
        }
        let showing = ctx.workspace().map(|w| w.root);
        let weak = app.as_weak();
        ctx.bridge.run(
            move |h| async move { h.install_update(move || showing).await },
            move |res| match res {
                // The installer runs; exit now without the close path (it would overwrite
                // the workspace to reopen).
                Ok(_exit) => std::process::exit(0),
                Err(e) => {
                    if let Some(app) = weak.upgrade() {
                        let api = app.global::<UpdateApi>();
                        api.set_error(e.to_string().into());
                        api.set_phase(UpdatePhase::Ask);
                    }
                }
            },
        );
    });

    // ---- AboutTab ----
    let api = app.global::<AboutApi>();
    let c = Rc::downgrade(ctx);
    api.on_check(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let api = app.global::<AboutApi>();
        if api.get_checking() {
            return;
        }
        api.set_checking(true);
        api.set_error("".into());
        api.set_up_to_date(false);
        let weak = app.as_weak();
        let done = move |res: Result<Option<core::updates::UpdateInfo>, String>| {
            let Some(app) = weak.upgrade() else { return };
            let api = app.global::<AboutApi>();
            api.set_checking(false);
            match res {
                Ok(found) => {
                    set_available(&app, found.as_ref());
                    api.set_up_to_date(found.is_none());
                }
                Err(e) => api.set_error(e.into()),
            }
        };
        if testing::update_status().is_some() {
            // Debug test mode: the real check of latest.json, for the fake version.
            let current = app.global::<App>().get_update().current.to_string();
            testing::real_check(&ctx, current, done);
        } else {
            ctx.bridge.run(|h| async move { h.check_for_update().await.map_err(|e| e.to_string()) }, done);
        }
    });
    let c = Rc::downgrade(ctx);
    api.on_open_releases(move || {
        if let Some(ctx) = c.upgrade()
            && let Err(e) = ctx.hangar().open_url(RELEASES_URL)
        {
            ctx.toast_error(e);
        }
    });
    let c = Rc::downgrade(ctx);
    api.on_open_log(move || {
        let Some(ctx) = c.upgrade() else { return };
        match core::logfile::open() {
            Ok(true) => {}
            Ok(false) => ctx.toast(crate::shell::ToastKind::Info, "The log is empty: nothing has gone wrong so far."),
            Err(e) => ctx.toast_error(e),
        }
    });
}
