//! WorkspaceSwitcher.tsx: the top bar's workspace popover (list, search, keyboard cursor,
//! pick, remove, "Add workspace…").

use std::cell::RefCell;
use std::rc::Rc;

use hangar_core as core;
use slint::{ComponentHandle, Model};

use crate::convert;
use crate::shell::Ctx;
use crate::shell::layers::{self, Exit};
use crate::ui::{App, AppWindow, SwitcherApi, WorkspaceSummary};


/// `shown`: every word of the query appears in "name path" (case-insensitive).
fn filter(list: &[core::workspace::WorkspaceSummary], q: &str) -> Vec<WorkspaceSummary> {
    let words: Vec<String> = q.trim().to_lowercase().split_whitespace().map(String::from).collect();
    list.iter()
        .filter(|w| {
            let hay = format!("{} {}", w.name, w.path).to_lowercase();
            words.iter().all(|x| hay.contains(x))
        })
        .map(convert::workspace_summary)
        .collect()
}

/// blockedByJob(): switching mid-clone would cut the job off, so refuse while anything runs.
fn blocked_by_job(ctx: &Ctx) -> bool {
    let jobs = ctx.jobs.running();
    let Some((_, label, _)) = jobs.first() else { return false };
    let more = if jobs.len() > 1 { format!(" (and {} more)", jobs.len() - 1) } else { String::new() };
    ctx.toast_error(format!("Wait for \"{label}\"{more} to finish before switching workspaces."));
    true
}

/// The popover opens or closes (closing, it animates out: src/shell/layers.rs).
fn set_open(app: &AppWindow, open: bool) {
    let api = app.global::<SwitcherApi>();
    api.set_open(open);
    layers::show(app, &api.get_layers(), open, Exit::Pop);
}

pub fn install(ctx: &Rc<Ctx>, app: &AppWindow) {
    let api = app.global::<SwitcherApi>();
    let list: Rc<RefCell<Vec<core::workspace::WorkspaceSummary>>> = Rc::default();

    // A press outside it (its Popover's `dismissed`), from the instance that's open.
    let weak = app.as_weak();
    api.on_dismiss(move |id| {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<SwitcherApi>();
            if layers::close(&api.get_layers(), Some(id), Exit::Pop.ms(&app)) {
                api.set_open(false);
            }
        }
    });

    let c = Rc::downgrade(ctx);
    let l = list.clone();
    api.on_toggle(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let api = app.global::<SwitcherApi>();
        if api.get_open() {
            set_open(&app, false);
            return;
        }
        // useEffect([isOpen]): a fresh query and cursor, then the list.
        api.set_query("".into());
        api.set_cursor(0);
        api.set_list_loaded(false);
        set_open(&app, true);
        let l = l.clone();
        let c = Rc::downgrade(&ctx);
        ctx.bridge.blocking(
            |h| h.list_workspaces(),
            move |found| {
                let Some(ctx) = c.upgrade() else { return };
                let Some(app) = ctx.app() else { return };
                let api = app.global::<SwitcherApi>();
                if !api.get_open() {
                    return;
                }
                let root = ctx.workspace().map(|w| w.root).unwrap_or_default();
                api.set_list(convert::model(found.iter().map(convert::workspace_summary).collect()));
                api.set_shown(convert::model(filter(&found, &api.get_query())));
                api.set_list_loaded(true);
                // Start the keyboard cursor on the workspace that's open.
                api.set_cursor(found.iter().position(|w| convert::same_path(&w.path, &root)).unwrap_or(0) as i32);
                *l.borrow_mut() = found;
            },
        );
    });
    let weak = app.as_weak();
    let l = list.clone();
    api.on_query_changed(move |q| {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<SwitcherApi>();
            api.set_shown(convert::model(filter(&l.borrow(), &q)));
            api.set_cursor(0);
        }
    });
    let weak = app.as_weak();
    api.on_move_cursor(move |d| {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<SwitcherApi>();
            let n = api.get_shown().row_count() as i32;
            let c = api.get_cursor();
            // Math.min(shown.length - 1, c + 1) / Math.max(0, c - 1)
            api.set_cursor(if d > 0 { (n - 1).min(c + d) } else { 0.max(c + d) });
        }
    });
    let c = Rc::downgrade(ctx);
    api.on_pick(move |i| {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let api = app.global::<SwitcherApi>();
        let Some(w) = api.get_shown().row_data(i.max(0) as usize) else { return };
        let root = ctx.workspace().map(|w| w.root).unwrap_or_default();
        if convert::same_path(&w.path, &root) {
            set_open(&app, false);
            return;
        }
        if !w.exists {
            ctx.toast_error(format!(
                "\"{}\" isn't there any more ({}). Remove it from the list with ×, or reconnect its drive.",
                w.name,
                convert::short_path(&w.path, 60)
            ));
            return;
        }
        if blocked_by_job(&ctx) {
            return;
        }
        set_open(&app, false);
        if w.is_workspace {
            ctx.open_workspace(&w.path);
        } else {
            app.global::<App>().invoke_open_setup(w.path.clone(), w.entry_count);
        }
    });
    let c = Rc::downgrade(ctx);
    api.on_add(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        if blocked_by_job(&ctx) {
            return;
        }
        set_open(&app, false);
        let c2 = Rc::downgrade(&ctx);
        crate::platform::pick_folder(&ctx.bridge, &app, "Choose a workspace folder, or a folder to turn into one", move |dir| {
            let (Some(ctx), Some(dir)) = (c2.upgrade(), dir) else { return };
            let root = ctx.workspace().map(|w| w.root).unwrap_or_default();
            if convert::same_path(&dir, &root) {
                return;
            }
            let insp = ctx.hangar().inspect_folder(&dir);
            if insp.is_workspace {
                ctx.open_workspace(&dir);
            } else if let Some(app) = ctx.app() {
                app.global::<App>().invoke_open_setup(dir.into(), insp.entry_count as i32);
            }
        });
    });
    let c = Rc::downgrade(ctx);
    let l = list.clone();
    api.on_remove(move |path| {
        let Some(ctx) = c.upgrade() else { return };
        match ctx.hangar().forget_workspace(&path) {
            Ok(s) => {
                ctx.set_settings(s);
                l.borrow_mut().retain(|w| w.path != path.as_str());
                if let Some(app) = ctx.app() {
                    let api = app.global::<SwitcherApi>();
                    api.set_list(convert::model(l.borrow().iter().map(convert::workspace_summary).collect()));
                    api.set_shown(convert::model(filter(&l.borrow(), &api.get_query())));
                }
            }
            Err(e) => ctx.toast_error(e),
        }
    });
}
