//! Area "workspace": WorkspaceScreen.tsx and what it renders (Sidebar, ProjectList,
//! DetailPanel / SubmoduleDetail / Summary, BranchesSection, OpenButtons).
//! UI: ui/areas/workspace/.
//!
//! The screen's React state lives in [`State`] (statuses, submodules, expanded rows, busy
//! repos, the bulk run); [`view::refresh`] derives what WorkspaceApi shows from it after every
//! change, as React re-renders. Git statuses load 4 at a time (STATUS_WORKERS); Fetch all /
//! Pull all are in `bulk.rs`, the row menu in `menu.rs`, Branches in `branches.rs`, the
//! GitHub avatar and VS Code's logo in `images.rs`.

mod branches;
mod bulk;
mod images;
mod menu;
mod summary;
mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::{Rc, Weak};
use std::time::Instant;

use hangar_core as core;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::convert;
use crate::shell::{Ctx, ToastKind};
use crate::ui::{self, App, Section, Sort, ViewKind, ViewRef, WorkspaceApi};

/// WorkspaceScreen STATUS_WORKERS
const STATUS_WORKERS: usize = 4;

/// statuses[path]: `core` None = couldn't be read (null); no entry = still loading.
#[derive(Clone)]
pub struct Slot {
    pub core: Option<core::git::GitStatus>,
    pub ui: ui::GitStatus,
    /// Why it couldn't be read (`core` None), for the panel to say.
    pub error: String,
}

/// One entry of subs[path], converted once.
#[derive(Clone)]
pub struct Sub {
    pub core: core::git::SubmoduleInfo,
    pub ui: ui::SubmoduleInfo,
}

/// bulk: { kind, done, total }
pub struct Bulk {
    pub kind: &'static str,
    pub done: usize,
    pub total: usize,
}

#[derive(Default)]
pub struct State {
    /// The workspace these belong to, and its categories (to tell Settings' edits apart).
    root: String,
    cats_sig: String,
    pub statuses: HashMap<String, Slot>,
    /// subs[path]: None = couldn't be read
    pub subs: HashMap<String, Option<Vec<Sub>>>,
    pub expanded: HashSet<String>,
    pub busy: HashMap<String, &'static str>,
    pub bulk: Option<Bulk>,
    pub loading: bool,
    /// statusGen and the paths left for the status workers
    status_gen: u64,
    queue: VecDeque<String>,
    last_refresh: Option<Instant>,
    /// The project list as this area last set it (so App.projects changes by other areas show).
    known: Vec<String>,
    known_paths: HashSet<String>,
    /// The visible rows: (key, is a submodule, project path, has submodules)
    pub row_keys: Vec<(String, bool, String, bool)>,
    pub cache: view::Cache,
    /// What each item of the open context menu does
    menu: Vec<menu::Action>,
    /// Submodule rows closing (view::reflow): key -> when they go.
    pub leaving: HashMap<String, Instant>,
}

pub struct Ws {
    /// Itself, for timers (the rows that close are dropped later).
    pub me: Weak<Ws>,
    pub ctx: Weak<Ctx>,
    pub st: RefCell<State>,
    pub rows: Rc<VecModel<ui::ListRow>>,
}

impl Ws {
    fn ctx(&self) -> Option<Rc<Ctx>> {
        self.ctx.upgrade()
    }

    fn api_do(&self, f: impl FnOnce(&WorkspaceApi)) {
        if let Some(app) = self.ctx().and_then(|c| c.app()) {
            f(&app.global::<WorkspaceApi>());
        }
    }

    fn root(&self) -> Option<String> {
        self.ctx()?.workspace().map(|w| w.root)
    }

    pub fn refresh_view(&self) {
        view::refresh(self);
    }

    fn toast(&self, kind: ToastKind, text: impl Into<String>) {
        if let Some(ctx) = self.ctx() {
            ctx.toast(kind, text);
        }
    }

    fn toast_error(&self, e: impl std::fmt::Display) {
        self.toast(ToastKind::Error, e.to_string());
    }
}

fn sig(list: &[core::workspace::ProjectEntry]) -> Vec<String> {
    list.iter().map(|p| format!("{p:?}")).collect()
}

fn cats_sig(ws: &core::WorkspaceView) -> String {
    format!("{:?}", ws.config.categories)
}

/// setProjects(list): the shared list (ctx), remembered as ours.
fn set_projects(ws: &Ws, list: Vec<core::workspace::ProjectEntry>) {
    let Some(ctx) = ws.ctx() else { return };
    {
        let mut st = ws.st.borrow_mut();
        st.known = sig(&list);
        st.known_paths = list.iter().map(|p| p.path.clone()).collect();
    }
    ctx.set_projects(list);
}

// ---------------------------------------------------------------- loading

/// refresh(): scan the projects, then load their statuses.
pub fn refresh(ws: &Rc<Ws>) {
    let Some(ctx) = ws.ctx() else { return };
    let Some(root) = ctx.workspace().map(|w| w.root) else { return };
    {
        let mut st = ws.st.borrow_mut();
        st.last_refresh = Some(Instant::now());
        st.loading = true;
    }
    ws.refresh_view();
    let w = ws.clone();
    let r = root.clone();
    ctx.bridge.blocking(
        move |h| h.scan_projects(&r),
        move |res| {
            // a workspace switched while scanning: drop it
            if w.root().as_deref() != Some(root.as_str()) {
                return;
            }
            w.st.borrow_mut().loading = false;
            match res {
                Ok(list) => {
                    set_projects(&w, list.clone());
                    load_statuses(&w, &list);
                }
                Err(e) => w.toast_error(e),
            }
            w.refresh_view();
        },
    );
}

/// loadStatuses(list): every git project, STATUS_WORKERS at a time; a newer call wins.
fn load_statuses(ws: &Rc<Ws>, list: &[core::workspace::ProjectEntry]) {
    let generation = {
        let mut st = ws.st.borrow_mut();
        st.status_gen += 1;
        st.queue = list.iter().filter(|p| p.is_git).map(|p| p.path.clone()).collect();
        st.status_gen
    };
    for _ in 0..STATUS_WORKERS {
        next_status(ws, generation);
    }
}

fn next_status(ws: &Rc<Ws>, generation: u64) {
    let path = {
        let mut st = ws.st.borrow_mut();
        if st.status_gen != generation {
            return;
        }
        st.queue.pop_front()
    };
    let Some(path) = path else { return };
    let w = ws.clone();
    load_one(ws, &path, Some(generation), Some(Box::new(move || next_status(&w, generation))));
}

/// loadOne(path): the git status, plus the submodules when it has any. With `gen`, the
/// result is dropped when a newer load started (isCurrent).
pub fn load_one(ws: &Rc<Ws>, path: &str, generation: Option<u64>, then: Option<Box<dyn FnOnce()>>) {
    let Some(ctx) = ws.ctx() else { return };
    let w = ws.clone();
    let p = path.to_string();
    let key = path.to_string();
    ctx.bridge.blocking(
        move |h| {
            // Debug builds: HANGAR_TEST_STATUS_DELAY=<ms> slows each status read, so the
            // panels' loading states can be seen and captured.
            #[cfg(debug_assertions)]
            if let Some(ms) = std::env::var("HANGAR_TEST_STATUS_DELAY").ok().and_then(|v| v.parse::<u64>().ok()) {
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            let (s, error) = match h.git_status(&p) {
                Ok(s) => (Some(s), String::new()),
                Err(e) => (None, e.to_string()),
            };
            let subs = match &s {
                Some(s) if s.submodules > 0 => Some(h.git_submodules(&p).ok()),
                _ => None,
            };
            (s, error, subs)
        },
        move |(s, error, subs)| {
            let current = generation.is_none_or(|g| w.st.borrow().status_gen == g);
            if current {
                {
                    let mut st = w.st.borrow_mut();
                    let ui = s.as_ref().map(convert::git_status).unwrap_or_default();
                    st.statuses.insert(key.clone(), Slot { core: s, ui, error });
                    if let Some(list) = subs {
                        let list = list.map(|l| l.into_iter().map(|c| Sub { ui: convert::submodule(&c), core: c }).collect());
                        st.subs.insert(key, list);
                    }
                }
                w.refresh_view();
            }
            if let Some(then) = then {
                then();
            }
        },
    );
}

/// The workspace changed (opened, switched or left): start over, like React's remount.
fn reset(ws: &Rc<Ws>) {
    let Some(ctx) = ws.ctx() else { return };
    let wsv = ctx.workspace();
    {
        let mut st = ws.st.borrow_mut();
        let generation = st.status_gen + 1;
        *st = State { status_gen: generation, loading: true, ..Default::default() };
        st.root = wsv.as_ref().map(|w| w.root.clone()).unwrap_or_default();
        st.cats_sig = wsv.as_ref().map(cats_sig).unwrap_or_default();
    }
    ws.rows.set_vec(Vec::new());
    ws.api_do(|api| {
        api.set_view(ViewRef { kind: ViewKind::Section, section: Section::Projects, category: "".into() });
        api.set_search("".into());
        api.set_search_q("".into());
        api.set_sort(Sort::Name);
        api.set_selected("".into());
        api.set_menu_open(false);
        crate::shell::layers::close(&api.get_menu_layers(), None, 0);
        api.set_detail(ui::DetailKind::Summary);
        api.set_loading(true);
        api.set_bulk_kind("".into());
        let env = ctx.env();
        let found = |name: &str| env.as_ref().is_some_and(|e| e.tools.iter().any(|t| t.name == name && t.found));
        api.set_has_vscode(found("VS Code"));
        api.set_has_terminal(found("Terminal"));
    });
    if wsv.is_some() {
        refresh(ws);
    }
}

// ---------------------------------------------------------------- selection

/// setSelected(key)
fn set_selected(ws: &Ws, key: &str) {
    ws.api_do(|api| api.set_selected(key.into()));
    ws.refresh_view();
}

/// Actions.select(key): selecting a submodule shows it in the list too.
fn select(ws: &Ws, key: &str) {
    {
        let mut st = ws.st.borrow_mut();
        let parents: Vec<String> =
            st.subs.iter().filter(|(_, l)| l.as_ref().is_some_and(|l| l.iter().any(|s| s.core.abs_path == key))).map(|(p, _)| p.clone()).collect();
        st.expanded.extend(parents);
    }
    set_selected(ws, key);
}

/// toggle(path, open?)
fn toggle(ws: &Ws, path: &str, open: Option<bool>) {
    {
        let mut st = ws.st.borrow_mut();
        let want = open.unwrap_or(!st.expanded.contains(path));
        if want {
            st.expanded.insert(path.to_string());
        } else {
            st.expanded.remove(path);
        }
    }
    ws.refresh_view();
}

/// setView(v) from the sidebar / summary: also clears the selection.
fn set_view(ws: &Ws, v: ViewRef) {
    ws.api_do(|api| {
        api.set_view(v);
        api.set_selected("".into());
    });
    ws.refresh_view();
}

/// replace(oldPath, entry): the moved / adopted / added project, sorted in, selected, reloaded.
fn replace(ws: &Rc<Ws>, old: &str, entry: core::workspace::ProjectEntry) {
    replace_entry(ws, old, entry, true);
}

/// replace() without selecting the entry (`select` false: the view stays as it is).
fn replace_entry(ws: &Rc<Ws>, old: &str, entry: core::workspace::ProjectEntry, select: bool) {
    let Some(ctx) = ws.ctx() else { return };
    let mut list: Vec<_> = ctx.projects().into_iter().filter(|p| p.path != old).collect();
    list.push(entry.clone());
    view::sort_by_name(&mut list);
    {
        let mut st = ws.st.borrow_mut();
        if old != entry.path {
            if let Some(s) = st.statuses.remove(old) {
                st.statuses.insert(entry.path.clone(), s);
            }
            if let Some(s) = st.subs.remove(old) {
                st.subs.insert(entry.path.clone(), s);
            }
        }
    }
    set_projects(ws, list);
    if select {
        set_selected(ws, &entry.path);
    } else {
        ws.refresh_view();
    }
    if entry.is_git {
        load_one(ws, &entry.path, None, None);
    }
}

/// setProjects(list.map(x => x.path === p.path ? e : x))
fn update_entry(ws: &Ws, entry: core::workspace::ProjectEntry) {
    let Some(ctx) = ws.ctx() else { return };
    let list: Vec<_> = ctx.projects().into_iter().map(|p| if p.path == entry.path { entry.clone() } else { p }).collect();
    set_projects(ws, list);
    ws.refresh_view();
}

fn project(ws: &Ws, path: &str) -> Option<core::workspace::ProjectEntry> {
    ws.ctx()?.projects().into_iter().find(|p| p.path == path)
}

/// Another area replaced App.projects (Add project's onAdded): pick the change up. A new
/// project is shown the way onAdded does it: its section, selected, its status loaded.
fn projects_changed(ws: &Rc<Ws>) {
    let Some(ctx) = ws.ctx() else { return };
    let list = ctx.projects();
    if sig(&list) == ws.st.borrow().known {
        return;
    }
    let before = ws.st.borrow().known_paths.clone();
    let added: Vec<_> = list.iter().filter(|p| !before.contains(&p.path)).cloned().collect();
    let mut sorted = list.clone();
    view::sort_by_name(&mut sorted);
    set_projects(ws, sorted);
    if let Some(p) = added.last() {
        ws.api_do(|api| api.set_view(ViewRef { kind: ViewKind::Section, section: convert::section(p.section), category: "".into() }));
        set_selected(ws, &p.path);
    }
    for p in added.iter().filter(|p| p.is_git) {
        load_one(ws, &p.path, None, None);
    }
    ws.refresh_view();
}

// ---------------------------------------------------------------- actions

fn open(ws: &Ws, kind: &str, path: &str) {
    let Some(ctx) = ws.ctx() else { return };
    let h = ctx.hangar();
    let res = match kind {
        "vscode" => h.open_in_vscode(path),
        "terminal" => h.open_in_terminal(path),
        _ => h.open_in_explorer(path),
    };
    if let Err(e) = res {
        ctx.toast_error(e);
    }
}

fn open_url(ws: &Ws, url: &str) {
    let Some(ctx) = ws.ctx() else { return };
    if let Err(e) = ctx.hangar().open_url(url) {
        ctx.toast_error(e);
    }
}

fn copy_path(ws: &Ws, path: &str) {
    if crate::platform::copy_text(path) {
        ws.toast(ToastKind::Info, "Path copied.");
    }
}

/// onOpen(row): VS Code when it's there, else Explorer.
fn open_row(ws: &Ws, key: &str) {
    let found = ws.ctx().and_then(|c| c.env()).is_some_and(|e| e.tools.iter().any(|t| t.name == "VS Code" && t.found));
    open(ws, if found { "vscode" } else { "explorer" }, key);
}

/// Actions.move(p, target)
fn move_project(ws: &Rc<Ws>, path: &str, target: Section) {
    let (Some(ctx), Some(root), Some(p)) = (ws.ctx(), ws.root(), project(ws, path)) else { return };
    let w = ws.clone();
    let path = path.to_string();
    let target_core = convert::section_back(target);
    ctx.bridge.blocking(
        move |h| h.move_project(&root, &path, target_core),
        move |res| match res {
            Ok(e) => {
                let t = view::title(&p);
                replace(&w, &p.path, e);
                w.toast(ToastKind::Ok, if target == Section::Archive { format!("Archived {t}.") } else { format!("Moved {t} to {}.", view::section_label(target)) });
            }
            Err(e) => w.toast_error(e),
        },
    );
}

/// Actions.unarchive(p)
fn unarchive(ws: &Rc<Ws>, path: &str) {
    let (Some(ctx), Some(root), Some(p)) = (ws.ctx(), ws.root(), project(ws, path)) else { return };
    let w = ws.clone();
    let path = path.to_string();
    ctx.bridge.blocking(
        move |h| h.unarchive_project(&root, &path),
        move |res| match res {
            Ok(e) => {
                let section = convert::section(e.section);
                replace(&w, &p.path, e);
                w.toast(ToastKind::Ok, format!("{} is back in {}.", view::title(&p), view::section_label(section)));
            }
            Err(e) => w.toast_error(e),
        },
    );
}

/// Actions.adopt(p)
fn adopt(ws: &Rc<Ws>, path: &str) {
    let (Some(ctx), Some(root)) = (ws.ctx(), ws.root()) else { return };
    match ctx.hangar().adopt_project(&root, path) {
        Ok(e) => replace(ws, path, e),
        Err(e) => ctx.toast_error(e),
    }
}

/// Summary's Adopt: the folder gets its metadata; the overview stays, with a toast.
fn adopt_in_place(ws: &Rc<Ws>, path: &str) {
    let (Some(ctx), Some(root)) = (ws.ctx(), ws.root()) else { return };
    match ctx.hangar().adopt_project(&root, path) {
        Ok(e) => {
            let t = view::title(&e);
            replace_entry(ws, path, e, false);
            ws.toast(ToastKind::Ok, format!("Adopted {t}."));
        }
        Err(e) => ctx.toast_error(e),
    }
}

/// CategoryPicker onChange -> Actions.setCategories(p, ids)
fn toggle_category(ws: &Ws, path: &str, id: &str) {
    let (Some(ctx), Some(root), Some(p)) = (ws.ctx(), ws.root(), project(ws, path)) else { return };
    let mut ids = p.meta.as_ref().map(|m| m.categories.clone()).unwrap_or_default();
    if ids.iter().any(|c| c == id) {
        ids.retain(|c| c != id);
    } else {
        ids.push(id.to_string());
    }
    match ctx.hangar().set_project_categories(&root, path, ids) {
        Ok(e) => update_entry(ws, e),
        Err(e) => ctx.toast_error(e),
    }
}

/// Actions.rename(p, name): "" clears the name.
fn rename(ws: &Ws, path: &str, name: &str) {
    let (Some(ctx), Some(root), Some(p)) = (ws.ctx(), ws.root(), project(ws, path)) else { return };
    let name = Some(name.trim()).filter(|n| !n.is_empty());
    let current = p.meta.as_ref().and_then(|m| m.name.as_deref()).map(str::trim).filter(|n| !n.is_empty());
    if current == name {
        return;
    }
    match ctx.hangar().set_project_name(&root, path, name) {
        Ok(e) => update_entry(ws, e),
        Err(e) => ctx.toast_error(e),
    }
}

/// Actions.attachSubs(parent, only)
fn attach_subs(ws: &Rc<Ws>, parent: &str, only: &str) {
    let Some(ctx) = ws.ctx() else { return };
    let w = ws.clone();
    let p = parent.to_string();
    let only = Some(only.to_string()).filter(|o| !o.is_empty());
    ctx.bridge.blocking(
        move |h| h.attach_submodules(&p, only.as_deref()),
        {
            let parent = parent.to_string();
            move |res: core::AppResult<Vec<core::git::AttachOutcome>>| {
                match res {
                    Ok(res) => {
                        let moved = res.iter().filter(|r| r.branch.is_some() && r.note.is_none()).count();
                        let behind: Vec<_> = res.iter().filter(|r| r.branch.is_some() && r.note.is_some()).collect();
                        let left: Vec<_> = res.iter().filter(|r| r.branch.is_none()).collect();
                        let mut parts = Vec::new();
                        if moved + behind.len() > 0 {
                            parts.push(format!("{} submodule(s) on their branch.", moved + behind.len()));
                        }
                        for r in behind.iter().chain(left.iter()) {
                            parts.push(format!("{}: {}", r.path, r.note.as_deref().unwrap_or("null")));
                        }
                        let text = if parts.is_empty() { "Nothing to change.".to_string() } else { parts.join(" ") };
                        w.toast(if left.is_empty() { ToastKind::Ok } else { ToastKind::Error }, text);
                    }
                    Err(e) => {
                        w.toast_error(e);
                        return;
                    }
                }
                load_one(&w, &parent, None, None);
            }
        },
    );
}

/// runGit(path, owner, kind, fn): a per-repo busy flag and a job, the result as a toast, then
/// the owner's status reloaded.
fn run_git(ws: &Rc<Ws>, path: &str, owner: &str, kind: &'static str) {
    let Some(ctx) = ws.ctx() else { return };
    {
        let mut st = ws.st.borrow_mut();
        if st.busy.contains_key(path) {
            return;
        }
        st.busy.insert(path.to_string(), kind);
    }
    ws.refresh_view();
    let name = convert::base_name(path);
    let verb = match kind {
        "fetch" => "Fetching",
        "pull" => "Pulling",
        _ => "Downloading the full history of",
    };
    let job = ctx.jobs.start(format!("{verb} {name}"), None);
    let p = path.to_string();
    let w = ws.clone();
    let path = path.to_string();
    let owner = owner.to_string();
    ctx.bridge.run(
        move |h| async move {
            match kind {
                "fetch" => {
                    h.git_fetch(&p).await.map_err(|e| e.to_string())?;
                    let h2 = h.clone();
                    let p2 = p.clone();
                    let s = tokio::task::spawn_blocking(move || h2.git_status(&p2).ok()).await.ok().flatten();
                    Ok(match s {
                        Some(s) if s.upstream.is_some() => {
                            let up = s.upstream.unwrap_or_default();
                            match s.behind.unwrap_or(0) {
                                0 => format!("Fetched {name}: up to date with {up}."),
                                n => format!("Fetched {name}: {n} new commit{} on {up} to pull.", if n == 1 { "" } else { "s" }),
                            }
                        }
                        _ => format!("Fetched {name}."),
                    })
                }
                "pull" => {
                    let out = h.git_pull(&p).await.map_err(|e| e.to_string())?;
                    let mut text = if out.commits == 0 {
                        format!("{name} is already up to date with {}.", out.upstream)
                    } else {
                        format!("Pulled {} commit{} into {name} ({}).", out.commits, if out.commits == 1 { "" } else { "s" }, out.branch)
                    };
                    if !out.moved_submodules.is_empty() {
                        text += &format!(" These submodules are now pinned to a different commit: {}.", out.moved_submodules.join(", "));
                    }
                    Ok(text)
                }
                _ => {
                    h.git_full_history(&p).await.map_err(|e| e.to_string())?;
                    Ok(format!("Downloaded the full history and all branches of {name}."))
                }
            }
        },
        move |res: Result<String, String>| {
            match res {
                Ok(t) => w.toast(ToastKind::Ok, t),
                Err(e) => w.toast_error(e),
            }
            drop(job);
            w.st.borrow_mut().busy.remove(&path);
            w.refresh_view();
            load_one(&w, &owner, None, None);
        },
    );
}

// ---------------------------------------------------------------- the list's keys

/// ProjectList onKey: arrows move / expand / collapse, Enter opens.
fn list_key(ws: &Rc<Ws>, key: &str) {
    let Some(app) = ws.ctx().and_then(|c| c.app()) else { return };
    let selected = app.global::<WorkspaceApi>().get_selected().to_string();
    let keys = ws.st.borrow().row_keys.clone();
    if keys.is_empty() {
        return;
    }
    let cur = keys.iter().find(|k| k.0 == selected).cloned();
    match key {
        "down" => {
            if let Some(k) = view::key_at(&keys, &selected, 1) {
                set_selected(ws, &k);
            }
        }
        "up" => {
            if let Some(k) = view::key_at(&keys, &selected, -1) {
                set_selected(ws, &k);
            }
        }
        "right" => {
            if let Some((k, false, _, true)) = cur {
                toggle(ws, &k, Some(true));
            }
        }
        "left" => match cur {
            Some((_, true, parent, _)) => set_selected(ws, &parent),
            Some((k, false, _, _)) => toggle(ws, &k, Some(false)),
            None => {}
        },
        "enter" => {
            if let Some((k, ..)) = cur {
                open_row(ws, &k);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- install

/// CSS `overflow-wrap: anywhere` for monospaced text, `cols` characters a line: each line breaks
/// after its last hyphen or space (Chrome's own break opportunities), and anywhere only when it
/// has none. Lines are joined with newlines.
pub(crate) fn wrap_anywhere(text: &str, cols: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut lines: Vec<String> = Vec::new();
    let mut start = 0;
    while chars.len() - start > cols {
        let end = start + cols;
        // a break after a hyphen or a space inside this line (a space is dropped at the break)
        let at = (start + 1..=end).rev().find(|&i| chars[i - 1] == '-' || chars[i] == ' ');
        match at {
            Some(i) if chars[i] == ' ' => {
                lines.push(chars[start..i].iter().collect());
                start = i + 1;
            }
            Some(i) => {
                lines.push(chars[start..i].iter().collect());
                start = i;
            }
            None => {
                lines.push(chars[start..end].iter().collect());
                start = end;
            }
        }
    }
    lines.push(chars[start..].iter().collect());
    lines.join("\n")
}

pub fn install(ctx: &Rc<Ctx>) {
    let Some(app) = ctx.app() else { return };
    let api = app.global::<WorkspaceApi>();
    let ws = Rc::new_cyclic(|me| Ws { me: me.clone(), ctx: Rc::downgrade(ctx), st: RefCell::new(State::default()), rows: Rc::new(VecModel::default()) });
    api.set_rows(ModelRc::from(ws.rows.clone()));

    // A workspace opened (or the window left it): start fresh, like the React screen's remount.
    let w = ws.clone();
    ctx.on_workspace_change(move |_| reset(&w));

    images::install(ctx, &ws);
    branches::install(ctx, &ws);

    let w = ws.clone();
    api.on_refresh(move || refresh(&w));
    api.on_wrap_anywhere(|t, cols| wrap_anywhere(&t, cols.max(1) as usize).into());
    api.on_words(|t| {
        let words: Vec<slint::SharedString> = t.split_whitespace().map(Into::into).collect();
        slint::ModelRc::new(slint::VecModel::from(words))
    });
    api.on_longest_word(|t| {
        t.split_whitespace().max_by_key(|w| w.chars().count()).unwrap_or("").into()
    });
    // Repos change while you work elsewhere: refresh when the window regains focus.
    let w = ws.clone();
    api.on_window_focused(move || {
        let stale = w.st.borrow().last_refresh.is_some_and(|t| t.elapsed().as_secs_f64() > 10.0);
        if stale && w.root().is_some() {
            refresh(&w);
        }
    });
    let w = ws.clone();
    api.on_projects_changed(move || projects_changed(&w));
    let w = ws.clone();
    api.on_config_changed(move || {
        let Some(view) = w.ctx().and_then(|c| c.workspace()) else { return };
        let changed = {
            let mut st = w.st.borrow_mut();
            let s = cats_sig(&view);
            let changed = st.root == view.root && st.cats_sig != s;
            st.cats_sig = s;
            changed
        };
        // onConfig: deleting a category edits project metadata too
        if changed {
            refresh(&w);
        }
    });
    let w = ws.clone();
    api.on_set_view(move |v| set_view(&w, v));
    let w = ws.clone();
    api.on_search_changed(move |_| w.refresh_view());
    let w = ws.clone();
    api.on_set_sort(move |s| {
        w.api_do(|api| api.set_sort(s));
        w.refresh_view();
    });
    let w = ws.clone();
    api.on_select(move |key| select(&w, &key));
    let w = ws.clone();
    api.on_select_from_summary(move |key| {
        let (Some(app), Some(p)) = (w.ctx().and_then(|c| c.app()), project(&w, &key)) else { return };
        let api = app.global::<WorkspaceApi>();
        if !view::in_view(&p, &api.get_view()) {
            api.set_view(ViewRef { kind: ViewKind::Section, section: convert::section(p.section), category: "".into() });
        }
        set_selected(&w, &key);
    });
    let w = ws.clone();
    api.on_toggle(move |key, how| {
        let open = match how.as_str() {
            "open" => Some(true),
            "close" => Some(false),
            _ => None,
        };
        toggle(&w, &key, open);
    });
    let w = ws.clone();
    api.on_open_row(move |key| open_row(&w, &key));
    let w = ws.clone();
    api.on_list_key(move |key| list_key(&w, &key));
    let w = ws.clone();
    api.on_run_all(move |kind| bulk::run_all(&w, if kind == "pull" { "pull" } else { "fetch" }));

    // ---- Actions ----
    let w = ws.clone();
    api.on_open(move |kind, path| open(&w, &kind, &path));
    let w = ws.clone();
    api.on_open_url(move |url| open_url(&w, &url));
    let w = ws.clone();
    api.on_move(move |path, target| move_project(&w, &path, target));
    let w = ws.clone();
    api.on_unarchive(move |path| unarchive(&w, &path));
    let w = ws.clone();
    api.on_adopt(move |path| adopt(&w, &path));
    let w = ws.clone();
    api.on_adopt_in_place(move |path| adopt_in_place(&w, &path));
    let w = ws.clone();
    api.on_toggle_category(move |path, id| toggle_category(&w, &path, &id));
    let w = ws.clone();
    api.on_copy_path(move |path| copy_path(&w, &path));
    let w = ws.clone();
    api.on_rename(move |path, name| rename(&w, &path, &name));
    let w = ws.clone();
    api.on_attach_subs(move |parent, only| attach_subs(&w, &parent, &only));
    let w = ws.clone();
    api.on_fetch(move |path, owner| run_git(&w, &path, &owner, "fetch"));
    let w = ws.clone();
    api.on_pull(move |path, owner| run_git(&w, &path, &owner, "pull"));
    let w = ws.clone();
    api.on_full_history(move |path, owner| run_git(&w, &path, &owner, "history"));
    let w = ws.clone();
    api.on_reload(move |owner| load_one(&w, &owner, None, None));
    let c = Rc::downgrade(ctx);
    api.on_manage_categories(move || {
        if let Some(app) = c.upgrade().and_then(|c| c.app()) {
            app.global::<App>().invoke_open_settings("categories".into());
        }
    });

    // ---- the row's context menu ----
    menu::install(ctx, &ws);
}

#[cfg(test)]
mod tests {
    use super::wrap_anywhere;

    #[test]
    fn wraps_like_chrome() {
        // the lines WebView2 drew for this remote in a 30-character column
        let url = "C:/Users/Yoink/AppData/Local/Temp/claude/ba3c586fcea5dd02/81840cba-1a5c-4348-b101-19b62b5c407f/scratchpad/remotes/dirty-repo.git";
        assert_eq!(
            wrap_anywhere(url, 30),
            "C:/Users/Yoink/AppData/Local/T\nemp/claude/ba3c586fcea5dd02/81\n840cba-1a5c-4348-b101-\n19b62b5c407f/scratchpad/remote\ns/dirty-repo.git"
        );
        assert_eq!(wrap_anywhere("short", 30), "short");
        assert_eq!(wrap_anywhere("ab cd ef", 5), "ab cd\nef");
    }
}
