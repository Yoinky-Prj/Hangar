//! CategoriesTab (SettingsDialog.tsx): the rows, add / update / delete_category and onConfig
//! (WorkspaceScreen.tsx: setWs({ ...ws, config }) then refresh(), since deleting a category
//! edits project metadata too).

use std::rc::Rc;

use slint::{ComponentHandle, Model, SharedString};

use super::State;
use crate::shell::Ctx;
use crate::ui::{App, AppWindow, CategoryRow, SettingsApi};

pub(super) fn install(ctx: &Rc<Ctx>, app: &AppWindow, state: &Rc<State>) {
    let api = app.global::<SettingsApi>();

    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_add_category(move |name, hex| {
        let Some(ctx) = c.upgrade() else { return false };
        let Some(ws) = ctx.workspace() else { return false };
        match ctx.hangar().add_category(&ws.root, &name, &hex) {
            Ok(cfg) => {
                on_config(&ctx, &st, cfg);
                true
            }
            Err(e) => {
                ctx.toast_error(e);
                false
            }
        }
    });

    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_update_category(move |id, name, hex| {
        let Some(ctx) = c.upgrade() else { return };
        let Some(ws) = ctx.workspace() else { return };
        match ctx.hangar().update_category(&ws.root, &id, &name, &hex) {
            Ok(cfg) => on_config(&ctx, &st, cfg),
            Err(e) => ctx.toast_error(e),
        }
    });

    // delete_category rewrites every project that used it: a worker thread.
    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_delete_category(move |id| {
        let Some(ctx) = c.upgrade() else { return };
        let Some(ws) = ctx.workspace() else { return };
        let (c, st) = (Rc::downgrade(&ctx), st.clone());
        let id = id.to_string();
        ctx.bridge.blocking(
            move |h| h.delete_category(&ws.root, &id),
            move |res| {
                let Some(ctx) = c.upgrade() else { return };
                match res {
                    Ok(cfg) => on_config(&ctx, &st, cfg),
                    Err(e) => ctx.toast_error(e),
                }
            },
        );
    });

    // input[type=color]: Chromium's colour picker popover (color.rs).
    super::color::install(app);

    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_projects_changed(move || {
        if let Some(ctx) = c.upgrade() {
            refresh_rows(&ctx, &st);
        }
    });
    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_ws_changed(move || {
        if let Some(ctx) = c.upgrade() {
            refresh_rows(&ctx, &st);
        }
    });
}

/// onConfig(cfg): setWs({ ...ws, config }) and refresh(). The refresh is the workspace
/// screen's: it rescans whenever App.ws's categories change.
fn on_config(ctx: &Rc<Ctx>, state: &Rc<State>, cfg: hangar_core::workspace::WorkspaceConfig) {
    ctx.set_workspace_config(cfg);
    refresh_rows(ctx, state);
}

/// The rows from ws.config.categories and App.projects (usage), changed in place: rows of
/// categories that stay keep their instances (and so their unsaved edits and focus).
pub(super) fn refresh_rows(ctx: &Ctx, state: &State) {
    let Some(app) = ctx.app() else { return };
    let cats = ctx.workspace().map(|w| w.config.categories).unwrap_or_default();
    let projects = app.global::<App>().get_projects();
    let usage = |id: &str| {
        projects.iter().filter(|p| p.has_meta && p.meta.categories.iter().any(|c| c.as_str() == id)).count() as i32
    };
    let next: Vec<CategoryRow> = cats
        .iter()
        .map(|c| CategoryRow { id: c.id.clone().into(), name: c.name.clone().into(), hex: c.color.clone().into(), usage: usage(&c.id) })
        .collect();
    sync(&state.rows, &next);
}

/// Make `model` equal `next` with as few row changes as possible (matched by id).
fn sync(model: &slint::VecModel<CategoryRow>, next: &[CategoryRow]) {
    let keep = |id: &SharedString| next.iter().any(|r| &r.id == id);
    for i in (0..model.row_count()).rev() {
        if !keep(&model.row_data(i).unwrap().id) {
            model.remove(i);
        }
    }
    for (i, row) in next.iter().enumerate() {
        let at = (i..model.row_count()).find(|&j| model.row_data(j).is_some_and(|r| r.id == row.id));
        match at {
            Some(j) if j == i => {
                if model.row_data(i).as_ref() != Some(row) {
                    model.set_row_data(i, row.clone());
                }
            }
            Some(j) => {
                model.remove(j);
                model.insert(i, row.clone());
            }
            None => model.insert(i, row.clone()),
        }
    }
}
