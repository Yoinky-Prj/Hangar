//! CloseGuard.tsx: closing the window while jobs run asks first. The shell opens it
//! (Ctx::request_close); the list follows App.jobs while it's open.

use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;

use crate::shell::Ctx;
use crate::shell::layers::{self, Exit};
use crate::ui::{AppWindow, CloseGuardApi};

pub fn install(ctx: &Rc<Ctx>, app: &AppWindow) {
    // jobs.some(j => j.cancel), and whether a clone or import would leave a half-copied folder
    {
        let weak = app.as_weak();
        let jobs = ctx.jobs.clone();
        ctx.jobs.on_change(move || {
            if let Some(app) = weak.upgrade() {
                let running = jobs.running();
                let api = app.global::<CloseGuardApi>();
                api.set_cancellable(running.iter().any(|(_, _, c)| *c));
                api.set_half_copied(running.iter().any(|(_, l, _)| l.starts_with("Cloning") || l.starts_with("Importing")));
            }
        });
    }
    let api = app.global::<CloseGuardApi>();
    // destroy(): close for good
    let c = Rc::downgrade(ctx);
    api.on_close_now(move || {
        if let Some(ctx) = c.upgrade() {
            ctx.quit();
        }
    });
    let weak = app.as_weak();
    api.on_keep_working(move || {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<CloseGuardApi>();
            if !api.get_stopping() {
                api.set_asking(false);
                layers::show(&app, &api.get_layers(), false, Exit::Modal);
            }
        }
    });
    // Cancel every cancellable job, give them time to clean up (e.g. remove a half-cloned
    // folder), then close.
    let c = Rc::downgrade(ctx);
    api.on_cancel_and_close(move || {
        let Some(ctx) = c.upgrade() else { return };
        if let Some(app) = ctx.app() {
            app.global::<CloseGuardApi>().set_stopping(true);
        }
        ctx.jobs.cancel_all();
        let c2 = Rc::downgrade(&ctx);
        ctx.jobs.when_idle(Duration::from_secs(15), move || {
            if let Some(ctx) = c2.upgrade() {
                ctx.quit();
            }
        });
    });
}
