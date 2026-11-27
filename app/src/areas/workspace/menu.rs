//! The row's right-click menu: WorkspaceScreen.tsx menuItems(row), openItems, gitItems.

use std::rc::Rc;

use hangar_core as core;
use slint::{ComponentHandle, Image};

use super::{Ws, view};
use crate::convert;
use crate::shell::Ctx;
use crate::shell::layers::{self, Exit};
use crate::ui::{App, Icons, MenuEntry, Section, WorkspaceApi};

/// What a menu item does (its MenuItem.onClick).
#[derive(Clone)]
pub enum Action {
    Open(&'static str, String),
    OpenUrl(String),
    Fetch(String, String),
    Pull(String, String),
    Select(String),
    CopyPath(String),
    Unarchive(String),
    Move(String, Section),
    Adopt(String),
}

struct Items {
    entries: Vec<MenuEntry>,
    actions: Vec<Action>,
}

impl Items {
    fn item(&mut self, label: impl Into<String>, icon: Image, full_color: bool, disabled: bool, action: Action) {
        self.entries.push(MenuEntry {
            id: self.actions.len().to_string().into(),
            label: label.into().into(),
            icon,
            full_color,
            disabled,
            ..Default::default()
        });
        self.actions.push(action);
    }
    fn sep(&mut self) {
        self.entries.push(MenuEntry { separator: true, id: "sep".into(), ..Default::default() });
    }
}

/// openItems(path, webUrl, host)
fn open_items(it: &mut Items, ctx: &Ctx, icons: &Icons, path: &str, web: Option<(String, String)>) {
    let app = ctx.app();
    let vscode = app.as_ref().map(|a| a.global::<App>().get_icons()).filter(|i| i.has_vscode).map(|i| i.vscode).unwrap_or_else(|| icons.get_vscode_app());
    let found = |name: &str| ctx.env().is_some_and(|e| e.tools.iter().any(|t| t.name == name && t.found));
    it.item("Open in Explorer", icons.get_explorer_app(), true, false, Action::Open("explorer", path.into()));
    it.item("Open in VS Code", vscode, true, !found("VS Code"), Action::Open("vscode", path.into()));
    it.item("Open in Terminal", icons.get_terminal_app(), true, !found("Terminal"), Action::Open("terminal", path.into()));
    if let Some((url, host)) = web {
        let name = if host == "github.com" { "GitHub".to_string() } else { host };
        it.item(format!("Open on {name}"), icons.get_github_mark(), false, false, Action::OpenUrl(url));
    }
}

/// gitItems(path, owner, s): Fetch and Pull (and a separator) for a repo with a remote.
fn git_items(it: &mut Items, ws: &Ws, icons: &Icons, path: &str, owner: &str, s: Option<&core::git::GitStatus>) {
    let Some(s) = s.filter(|s| !s.remotes.is_empty()) else { return };
    let busy = ws.st.borrow().busy.contains_key(path);
    let blocker = view::pull_blocker(Some(s));
    it.item("Fetch", icons.get_cloud_download(), false, busy, Action::Fetch(path.into(), owner.into()));
    let behind = s.behind.unwrap_or(0);
    let label = if behind > 0 { format!("Pull {behind} commit{}", if behind == 1 { "" } else { "s" }) } else { "Pull".into() };
    it.item(label, icons.get_arrow_down_to_line(), false, busy || blocker.is_some(), Action::Pull(path.into(), owner.into()));
    it.sep();
}

/// menuItems(row)
fn menu_items(ws: &Ws, ctx: &Ctx, icons: &Icons, key: &str) -> Option<Items> {
    let projects = ctx.projects();
    let mut it = Items { entries: Vec::new(), actions: Vec::new() };
    if let Some(p) = projects.iter().find(|p| p.path == key) {
        let remote = p.meta.as_ref().and_then(|m| m.source.remote.as_ref());
        open_items(&mut it, ctx, icons, &p.path, remote.map(|r| (r.url.clone(), r.host.clone())));
        it.sep();
        if p.is_git {
            let s = ws.st.borrow().statuses.get(&p.path).and_then(|s| s.core.clone());
            git_items(&mut it, ws, icons, &p.path, &p.path, s.as_ref());
        }
        let section = convert::section(p.section);
        if section == Section::Archive {
            it.item("Unarchive", icons.get_undo_2(), false, false, Action::Unarchive(p.path.clone()));
        }
        if section != Section::Projects {
            it.item("Move to Projects", icons.get_briefcase(), false, false, Action::Move(p.path.clone(), Section::Projects));
        }
        if section != Section::Reference {
            it.item("Move to Reference", icons.get_book_open(), false, false, Action::Move(p.path.clone(), Section::Reference));
        }
        if section != Section::Archive {
            it.item("Archive", icons.get_archive(), false, false, Action::Move(p.path.clone(), Section::Archive));
        }
        it.sep();
        if !p.managed {
            it.item("Adopt into Hangar", icons.get_circle_check(), false, false, Action::Adopt(p.path.clone()));
        }
        it.item("Copy path", icons.get_copy(), false, false, Action::CopyPath(p.path.clone()));
        return Some(it);
    }
    // a submodule row
    let (parent, sm) = {
        let st = ws.st.borrow();
        projects.iter().find_map(|p| {
            st.subs.get(&p.path).and_then(|s| s.as_ref()).and_then(|l| l.iter().find(|s| s.core.abs_path == key)).map(|s| (p.clone(), s.core.clone()))
        })?
    };
    let web = sm.remote.as_ref().map(|r| (view::repo_web_url(r), r.host.clone()));
    open_items(&mut it, ctx, icons, &sm.abs_path, web);
    it.sep();
    git_items(&mut it, ws, icons, &sm.abs_path, &parent.path, sm.status.as_ref());
    it.item(format!("Show {}", view::title(&parent)), icons.get_chevron_right(), false, false, Action::Select(parent.path.clone()));
    it.item("Copy path", icons.get_copy(), false, false, Action::CopyPath(sm.abs_path.clone()));
    Some(it)
}

pub fn install(ctx: &Rc<Ctx>, ws: &Rc<Ws>) {
    let Some(app) = ctx.app() else { return };
    let api = app.global::<WorkspaceApi>();

    // onContext(e, row): select the row (done by the list) and open the menu at the pointer.
    let w = ws.clone();
    api.on_context_menu(move |key, x, y| {
        let Some(ctx) = w.ctx() else { return };
        let Some(app) = ctx.app() else { return };
        let icons = app.global::<Icons>();
        let Some(items) = menu_items(&w, &ctx, &icons, &key) else { return };
        w.st.borrow_mut().menu = items.actions;
        let api = app.global::<WorkspaceApi>();
        api.set_menu_items(convert::model(items.entries));
        api.set_menu_x(x);
        api.set_menu_y(y);
        // A menu still up goes at once, so the new one mounts (and measures) afresh.
        let m = api.get_menu_layers();
        layers::close(&m, None, 0);
        layers::open(&m);
        api.set_menu_open(true);
    });

    // The menu closed itself (Escape, a press outside, a pick): it animates out.
    let weak = app.as_weak();
    api.on_close_menu(move |id| {
        if let Some(app) = weak.upgrade() {
            let api = app.global::<WorkspaceApi>();
            if layers::close(&api.get_menu_layers(), Some(id), Exit::Pop.ms(&app)) {
                api.set_menu_open(false);
            }
        }
    });

    let w = ws.clone();
    api.on_menu_activated(move |id| {
        let Ok(i) = id.parse::<usize>() else { return };
        let Some(action) = w.st.borrow().menu.get(i).cloned() else { return };
        match action {
            Action::Open(kind, path) => super::open(&w, kind, &path),
            Action::OpenUrl(url) => super::open_url(&w, &url),
            Action::Fetch(path, owner) => super::run_git(&w, &path, &owner, "fetch"),
            Action::Pull(path, owner) => super::run_git(&w, &path, &owner, "pull"),
            Action::Select(path) => super::set_selected(&w, &path),
            Action::CopyPath(path) => super::copy_path(&w, &path),
            Action::Unarchive(path) => super::unarchive(&w, &path),
            Action::Move(path, s) => super::move_project(&w, &path, s),
            Action::Adopt(path) => super::adopt(&w, &path),
        }
    });
}
