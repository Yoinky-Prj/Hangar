//! Area "settings": SettingsDialog.tsx (GitHub, Categories, Environment, Workspace) and the
//! About tab (Update.tsx AboutTab, ported by the start area; this module keeps the stub's
//! "Check for updates" wiring). UI: ui/areas/settings/.
//!
//! - `github`: device-code sign-in (github_start_device, then github_poll_device every
//!   `interval` s, SlowDown raising it), personal access token, sign-out, the client id.
//! - `categories`: the rows (kept in place, so a row keeps unsaved edits), add / rename /
//!   recolour / delete, then onConfig (ctx.set_workspace_config + WorkspaceApi.refresh).
//! - `color`: input[type=color]'s native colour dialog (ChooseColorW, as Chromium).
//! - `text`: util.ts fmtDate / untilTime, TokenLine, the hint markup.
//! - Workspace tab: "Remove from Hangar" (forget_workspace -> ctx.set_settings, toast,
//!   ctx.leave_workspace; refused while ctx.jobs runs).
//! - `preview` (debug builds): HANGAR_SETTINGS opens the dialog in a given state for the
//!   side-by-side screenshots.

mod categories;
mod color;
mod github;
#[cfg(debug_assertions)]
mod preview;
mod text;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, VecModel};

use crate::convert;
use crate::shell::{Ctx, ToastKind};
use crate::ui::{App, CategoryRow, SettingsApi};

const RELEASES_URL: &str = "https://github.com/Yoinky-Prj/Hangar/releases";

/// The dialog's own state on the Rust side.
pub(crate) struct State {
    /// SettingsApi.categories, updated in place.
    rows: Rc<VecModel<CategoryRow>>,
    /// Bumped whenever GitHubTab mounts or unmounts (results of its calls that land after
    /// that are dropped, as React's setState on an unmounted component is).
    mount: Cell<u64>,
    /// Bumped when device polling stops; the poll timer and in-flight polls check it.
    poll_gen: Cell<u64>,
    poll_timer: RefCell<Option<slint::Timer>>,
}

pub fn install(ctx: &Rc<Ctx>) {
    let Some(app) = ctx.app() else { return };
    let api = app.global::<SettingsApi>();
    let state = Rc::new(State { rows: Rc::new(VecModel::default()), mount: Cell::new(0), poll_gen: Cell::new(0), poll_timer: RefCell::new(None) });
    api.set_categories(state.rows.clone().into());

    // helpers the .slint side calls
    api.on_trim(|s| s.trim().into());
    api.on_parse_color(|hex| convert::hex_color(&hex));
    api.on_rich(|s| text::rich(&s));
    api.on_fmt_date(|iso| text::fmt_date(&iso).into());
    api.on_token_line(|t| text::token_line(&t).into());

    // App.open-settings(tab)
    let weak = app.as_weak();
    let (c, st) = (Rc::downgrade(ctx), state.clone());
    app.global::<App>().on_open_settings(move |tab| {
        let (Some(app), Some(ctx)) = (weak.upgrade(), c.upgrade()) else { return };
        let api = app.global::<SettingsApi>();
        api.set_tab(tab);
        api.set_up_to_date(false);
        api.set_about_error("".into());
        categories::refresh_rows(&ctx, &st);
        api.set_open(true);
    });

    // onClose (the dialog unmounts: GitHubTab's cleanup stops polling)
    let weak = app.as_weak();
    let st = state.clone();
    api.on_close(move || {
        if let Some(app) = weak.upgrade() {
            github::unmount(&app, &st);
            app.global::<SettingsApi>().set_open(false);
        }
    });
    let weak = app.as_weak();
    let st = state.clone();
    api.on_tab_changed(move || {
        if let Some(app) = weak.upgrade()
            && app.global::<SettingsApi>().get_tab() != "github"
        {
            github::unmount(&app, &st);
        }
    });

    github::install(ctx, &app, &state);
    categories::install(ctx, &app, &state);
    install_workspace_tab(ctx, &app, &state);
    install_about(ctx, &app);
    #[cfg(debug_assertions)]
    preview::install(ctx, &state);
}

/// WorkspaceTab's onRemove (WorkspaceScreen.tsx): not while jobs run; forget the workspace,
/// say so, close the dialog and go back to the start screen.
fn install_workspace_tab(ctx: &Rc<Ctx>, app: &crate::ui::AppWindow, state: &Rc<State>) {
    let c = Rc::downgrade(ctx);
    let st = state.clone();
    app.global::<SettingsApi>().on_remove_workspace(move || {
        let Some(ctx) = c.upgrade() else { return false };
        let Some(app) = ctx.app() else { return false };
        let Some(ws) = ctx.workspace() else { return false };
        if let Some((_, label, _)) = ctx.jobs.running().into_iter().next() {
            ctx.toast(ToastKind::Error, format!("Wait for \"{label}\" to finish before removing this workspace."));
            return false;
        }
        match ctx.hangar().forget_workspace(&ws.root) {
            Ok(s) => ctx.set_settings(s),
            Err(e) => {
                ctx.toast_error(e);
                return false;
            }
        }
        ctx.toast(ToastKind::Ok, format!("Removed \"{}\" from Hangar. Its folder is untouched.", ws.config.name));
        github::unmount(&app, &st);
        app.global::<SettingsApi>().set_open(false);
        ctx.leave_workspace();
        true
    });
}

/// About (Update.tsx AboutTab): the stub's update check, kept until the start area's
/// AboutTab replaces it at integration.
fn install_about(ctx: &Rc<Ctx>, app: &crate::ui::AppWindow) {
    let api = app.global::<SettingsApi>();
    let weak = app.as_weak();
    let c = Rc::downgrade(ctx);
    api.on_check_for_update(move || {
        let (Some(app), Some(ctx)) = (weak.upgrade(), c.upgrade()) else { return };
        let api = app.global::<SettingsApi>();
        api.set_checking(true);
        api.set_about_error("".into());
        api.set_up_to_date(false);
        let weak = app.as_weak();
        let c = Rc::downgrade(&ctx);
        ctx.bridge.run(
            |h| async move { h.check_for_update().await },
            move |res| {
                let (Some(app), Some(ctx)) = (weak.upgrade(), c.upgrade()) else { return };
                let api = app.global::<SettingsApi>();
                api.set_checking(false);
                match res {
                    Ok(found) => {
                        api.set_up_to_date(found.is_none());
                        let s = ctx.hangar().update_status();
                        app.global::<App>().set_update(convert::update_status(&s));
                    }
                    Err(e) => api.set_about_error(e.to_string().into()),
                }
            },
        );
    });
    let c = Rc::downgrade(ctx);
    api.on_open_releases(move || {
        if let Some(ctx) = c.upgrade()
            && let Err(e) = ctx.hangar().open_url(RELEASES_URL)
        {
            ctx.toast(ToastKind::Error, e.to_string());
        }
    });
}
