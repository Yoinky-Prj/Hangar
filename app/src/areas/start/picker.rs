//! WorkspacePicker (StartScreens.tsx): the landing page's list, "Choose folder…", and the
//! setup card for a folder that isn't a workspace yet.

use std::rc::Rc;

use slint::{ComponentHandle, Model};

use crate::convert;
use crate::shell::Ctx;
use crate::ui::{AppWindow, PickerApi};

use super::load_list;

/// useEffect([settings.workspaces]): (re)load the list.
fn reload(ctx: &Rc<Ctx>) {
    let Some(app) = ctx.app() else { return };
    let api = app.global::<PickerApi>();
    // React keeps the old list while it reloads; only the first load shows nothing.
    if api.get_list().row_count() == 0 {
        api.set_list_loaded(false);
    }
    load_list(ctx, |ctx, list| {
        if let Some(app) = ctx.app() {
            let api = app.global::<PickerApi>();
            api.set_list(convert::model(list.iter().map(convert::workspace_summary).collect()));
            api.set_list_loaded(true);
        }
    });
}

pub fn install(ctx: &Rc<Ctx>, app: &AppWindow) {
    let api = app.global::<PickerApi>();

    // The start screen shows (boot without a workspace, or leaving one): a fresh picker.
    ctx.on_workspace_change(|ctx| {
        if ctx.workspace().is_some() {
            return;
        }
        if let Some(app) = ctx.app() {
            let api = app.global::<PickerApi>();
            api.set_has_pending(false);
            api.set_busy(false);
        }
        reload(ctx);
    });

    let c = Rc::downgrade(ctx);
    api.on_consider(move |path| {
        if let Some(ctx) = c.upgrade() {
            consider(&ctx, path.to_string());
        }
    });
    let c = Rc::downgrade(ctx);
    api.on_choose(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let c2 = Rc::downgrade(&ctx);
        crate::platform::pick_folder(&ctx.bridge, &app, "Choose a workspace folder", move |dir| {
            if let (Some(ctx), Some(dir)) = (c2.upgrade(), dir) {
                consider(&ctx, dir);
            }
        });
    });
    let c = Rc::downgrade(ctx);
    api.on_init_pending(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let api = app.global::<PickerApi>();
        if !api.get_has_pending() {
            return;
        }
        let path = api.get_pending_path().to_string();
        api.set_busy(true);
        match ctx.hangar().init_workspace(&path) {
            Ok(view) => {
                api.set_has_pending(false);
                api.set_busy(false);
                ctx.show_workspace(view);
            }
            Err(e) => {
                api.set_busy(false);
                ctx.toast_error(e);
            }
        }
    });
    let weak = app.as_weak();
    api.on_cancel_pending(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<PickerApi>().set_has_pending(false);
        }
    });
    // × on a row: setSettings(await api.forgetWorkspace(p)), and the list follows settings.
    let c = Rc::downgrade(ctx);
    api.on_forget(move |path| {
        let Some(ctx) = c.upgrade() else { return };
        match ctx.hangar().forget_workspace(&path) {
            Ok(s) => {
                ctx.set_settings(s);
                reload(&ctx);
            }
            Err(e) => ctx.toast_error(e),
        }
    });
}

/// consider(path): open a workspace, or ask to set the folder up.
pub fn consider(ctx: &Rc<Ctx>, path: String) {
    let Some(app) = ctx.app() else { return };
    let api = app.global::<PickerApi>();
    let insp = ctx.hangar().inspect_folder(&path);
    if !insp.exists {
        ctx.toast_error(format!("{path} doesn't exist any more."));
        return;
    }
    if insp.is_workspace {
        api.set_busy(true);
        // open_workspace toasts its own error; the picker stays usable either way.
        ctx.open_workspace(&path);
        api.set_busy(false);
    } else {
        api.set_pending(convert::folder_inspection(&insp));
        api.set_pending_path(path.into());
        api.set_has_pending(true);
    }
}
