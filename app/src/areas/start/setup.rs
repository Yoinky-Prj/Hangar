//! WorkspaceSetupDialog (WorkspaceSetup.tsx): App.open-setup(path, entry-count).

use std::rc::Rc;

use slint::ComponentHandle;

use crate::shell::Ctx;
use crate::shell::layers::{self, Exit};
use crate::ui::{App, AppWindow, SetupApi};

pub fn install(ctx: &Rc<Ctx>, app: &AppWindow) {
    let weak = app.as_weak();
    app.global::<App>().on_open_setup(move |path, count| {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<SetupApi>();
            api.set_path(path);
            api.set_entry_count(count);
            api.set_busy(false);
            api.set_open(true);
            layers::open_modal(&app, &api.get_layers());
        }
    });
    let api = app.global::<SetupApi>();
    let weak = app.as_weak();
    api.on_close(move || {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<SetupApi>();
            if !api.get_busy() {
                api.set_open(false);
                layers::show(&app, &api.get_layers(), false, Exit::Modal);
            }
        }
    });
    let c = Rc::downgrade(ctx);
    api.on_create(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let api = app.global::<SetupApi>();
        api.set_busy(true);
        match ctx.hangar().init_workspace(&api.get_path()) {
            Ok(view) => {
                api.set_busy(false);
                api.set_open(false);
                layers::show(&app, &api.get_layers(), false, Exit::Modal);
                ctx.show_workspace(view);
            }
            Err(e) => {
                api.set_busy(false);
                ctx.toast_error(e);
            }
        }
    });
}
