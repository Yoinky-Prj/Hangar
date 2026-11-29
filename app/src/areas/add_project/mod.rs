//! Area "add-project": AddProjectDialog.tsx. UI: ui/areas/add-project/.
//!
//! The React component's state lives in [`State`]; each handler changes it and then pushes
//! what the UI shows ([`Dialog::push`]). Text fields are two-way bound in Slint and read
//! back here when they matter. React's effects are explicit calls after the change that
//! would have triggered them:
//! - [`Dialog::target_changed`]: the repo to clone changed: branch suggestions
//!   (github_branches), and the section / history / folder defaults (yours: Projects + full
//!   history, others': Reference + latest commit only);
//! - [`Dialog::load_repos_once`]: "From GitHub" refreshes your repos once per opening (the
//!   cached list from the last opening shows meanwhile: React's repoCache);
//! - [`Dialog::parse_soon`] (150 ms) and [`Dialog::search_effect`] (450 ms): Search / URL;
//! - [`Dialog::new_name_effect`]: New's folder-name preview.
//!
//! Jobs (clone, create, import) register with `ctx.jobs` (cancellable, so closing the window
//! asks first) and follow `Event::JobProgress` for their job id. On success the dialog closes
//! and the project goes into the list, its section is shown and it's selected (onAdded).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;

use hangar_core as core;
use core::github::GhRepo;
use core::meta::Section;
use core::naming::RepoRef;
use slint::{ComponentHandle, SharedString};

use crate::bridge;
use crate::convert;
use crate::jobs::JobGuard;
use crate::shell::layers::{self, Exit};
use crate::shell::{Ctx, ToastKind};
use crate::ui::{self, AddProjectApi, App};

#[cfg(any(debug_assertions, feature = "drive"))]
mod fake;

/// The dialog's React state (what isn't a two-way bound text field).
#[derive(Default)]
struct State {
    /// Bumped on every open and close: results of an earlier opening are dropped (React
    /// unmounts the dialog).
    session: u64,
    tab: String,
    busy: bool,
    job_id: Option<String>,
    /// Selected category ids.
    cats: Vec<String>,
    // ---- From GitHub ----
    repos: Option<Vec<GhRepo>>,
    repos_err: Option<String>,
    repos_loading: bool,
    loaded_once: bool,
    owner: String,
    pick: Option<GhRepo>,
    // ---- Search / URL ----
    parsed: Option<RepoRef>,
    results: Option<Vec<GhRepo>>,
    searching: bool,
    search_err: Option<String>,
    found: Option<GhRepo>,
    /// Bumped whenever the search effect runs again (React's `alive` flag).
    search_gen: u64,
    // ---- the clone target, as the effects last saw it: (owner, repo) ----
    target_key: Option<(String, String)>,
    branch_options: Vec<String>,
    branch_gen: u64,
    auto_folder: String,
    // ---- Import ----
    imp: Option<core::importer::ImportInspection>,
}

struct Dialog {
    ctx: Weak<Ctx>,
    st: RefCell<State>,
    parse_timer: slint::Timer,
    search_timer: slint::Timer,
    /// WorkspaceScreen's repoCache: your repos from the last load, and whose they are
    /// (dropped on a sign-in / sign-out in Settings, a workspace change, or a different login).
    cache: RefCell<Option<(String, Vec<GhRepo>)>>,
}

/// api.ts SECTION_LABEL
fn section_label(s: Section) -> &'static str {
    match s {
        Section::Projects => "Projects",
        Section::Reference => "Reference",
        Section::Archive => "Archive",
    }
}

/// api.ts remoteKey
fn remote_key(host: &str, owner: &str, repo: &str) -> String {
    format!("{host}/{owner}/{repo}").to_lowercase()
}

/// Number.toLocaleString() for counts: 1234567 -> "1,234,567".
fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// util.ts progressLabel
fn progress_label(p: &core::git::JobProgress) -> String {
    let frac = if p.total > 0 { format!(" {} / {}", group(p.current), group(p.total)) } else { String::new() };
    let detail = p.detail.as_deref().filter(|d| !d.is_empty());
    let sub = detail.map(|d| format!(" ({d})")).unwrap_or_default();
    match p.stage.as_str() {
        "receiving" => format!("Downloading objects{frac} · {}{sub}", convert::fmt_bytes(p.bytes as f64)),
        "resolving" => format!("Resolving deltas{frac}{sub}"),
        "checkout" => format!("Checking out files{frac}"),
        "submodule" => format!("Submodule {}", p.detail.as_deref().unwrap_or("")),
        "connecting" => "Asking the remote for its default branch…".into(),
        "copying" => format!("Copying files{frac} · {}", convert::fmt_bytes(p.bytes as f64)),
        other => other.to_string(),
    }
}

/// util.ts progressPct / 100, or -1 (indeterminate)
fn progress_value(p: &core::git::JobProgress) -> f32 {
    if p.total == 0 {
        return -1.0;
    }
    ((p.current as f64 / p.total as f64 * 100.0).round().min(100.0) / 100.0) as f32
}

fn section_of(id: &str) -> Section {
    if id == "reference" { Section::Reference } else { Section::Projects }
}

impl Dialog {
    fn app(&self) -> Option<(Rc<Ctx>, ui::AppWindow)> {
        let ctx = self.ctx.upgrade()?;
        let app = ctx.app()?;
        Some((ctx, app))
    }

    fn session(&self) -> u64 {
        self.st.borrow().session
    }

    /// The signed-in account (None while loading or signed out).
    fn account(ctx: &Ctx) -> Option<core::github::Account> {
        ctx.account().flatten()
    }

    /// `mine`: your login and organizations, lower-cased.
    fn mine(ctx: &Ctx) -> HashSet<String> {
        match Self::account(ctx) {
            Some(a) => std::iter::once(a.login.clone()).chain(a.orgs.iter().cloned()).map(|s| s.to_lowercase()).collect(),
            None => HashSet::new(),
        }
    }

    /// `existing`: the workspace's projects by remoteKey of their remote.
    fn existing(ctx: &Ctx) -> HashMap<String, core::workspace::ProjectEntry> {
        let mut m = HashMap::new();
        for p in ctx.projects() {
            if let Some(r) = p.meta.as_ref().and_then(|m| m.source.remote.as_ref()) {
                m.insert(remote_key(&r.host, &r.owner, &r.repo), p.clone());
            }
        }
        m
    }

    /// `target`: the picked repo (From GitHub), or the parsed / found one (Search / URL).
    fn target(st: &State) -> Option<RepoRef> {
        match st.tab.as_str() {
            "github" => st.pick.as_ref().map(|p| RepoRef::new("github.com", &p.owner, &p.name)),
            "url" => st.parsed.clone().or_else(|| st.found.as_ref().map(|f| RepoRef::new("github.com", &f.owner, &f.name))),
            _ => None,
        }
    }

    // ------------------------------------------------------------------ pushing to the UI

    /// Everything the UI shows that derives from the state (not the bound text fields).
    fn push(&self) {
        let Some((ctx, app)) = self.app() else { return };
        let api = app.global::<AddProjectApi>();
        let st = self.st.borrow();
        let existing = Self::existing(&ctx);
        let mine = Self::mine(&ctx);
        let me = Self::account(&ctx).map(|a| a.login);

        api.set_busy(st.busy);

        // CategoryPicker
        let cats = ctx
            .workspace()
            .map(|w| {
                w.config
                    .categories
                    .iter()
                    .map(|c| ui::CategoryPick {
                        id: c.id.clone().into(),
                        name: c.name.clone().into(),
                        color: convert::hex_color(&c.color),
                        on: st.cats.iter().any(|x| x == &c.id),
                    })
                    .collect()
            })
            .unwrap_or_default();
        api.set_categories(convert::model(cats));
        api.set_auto_folder(st.auto_folder.clone().into());

        let row = |r: &GhRepo, sel: Option<&GhRepo>| ui::RepoRow {
            repo: convert::gh_repo(r),
            in_ws: existing.contains_key(&remote_key("github.com", &r.owner, &r.name)),
            on: sel.is_some_and(|s| s.full_name == r.full_name),
            stars: if r.stars > 0 { group(r.stars).into() } else { SharedString::new() },
            pushed: convert::rel_time(r.pushed_at.as_deref().unwrap_or("")).into(),
        };

        // From GitHub: owners and the shown list
        api.set_repos_loaded(st.repos.is_some());
        api.set_repos_error(st.repos_err.clone().unwrap_or_default().into());
        api.set_repos_loading(st.repos_loading);
        let repos = st.repos.as_deref().unwrap_or(&[]);
        let mut owners: Vec<String> = Vec::new();
        for r in repos {
            if !owners.contains(&r.owner) {
                owners.push(r.owner.clone());
            }
        }
        owners.sort_by(|a, b| {
            use std::cmp::Ordering;
            if me.as_deref() == Some(a.as_str()) {
                return Ordering::Less;
            }
            if me.as_deref() == Some(b.as_str()) {
                return Ordering::Greater;
            }
            let am = !mine.contains(&a.to_lowercase());
            let bm = !mine.contains(&b.to_lowercase());
            am.cmp(&bm).then_with(|| a.to_lowercase().cmp(&b.to_lowercase())).then_with(|| a.cmp(b))
        });
        api.set_owners(convert::model(owners.iter().map(SharedString::from).collect()));
        api.set_owner(st.owner.clone().into());
        let q = api.get_filter().trim().to_lowercase();
        let shown: Vec<ui::RepoRow> = repos
            .iter()
            .filter(|r| {
                (st.owner == "all" || r.owner == st.owner)
                    && (q.is_empty() || r.full_name.to_lowercase().contains(&q) || r.description.as_deref().unwrap_or("").to_lowercase().contains(&q))
            })
            .map(|r| row(r, st.pick.as_ref()))
            .collect();
        api.set_repos(convert::model(shown));
        api.set_picked(st.pick.as_ref().map(|p| p.full_name.clone()).unwrap_or_default().into());

        // Search / URL
        api.set_query_long(api.get_query().trim().chars().count() >= 2);
        api.set_has_parsed(st.parsed.is_some());
        api.set_parsed(st.parsed.as_ref().map(convert::repo_ref).unwrap_or_default());
        api.set_searching(st.searching);
        api.set_results_loaded(st.results.is_some());
        api.set_results(convert::model(st.results.as_deref().unwrap_or(&[]).iter().map(|r| row(r, st.found.as_ref())).collect()));
        api.set_search_error(st.search_err.clone().unwrap_or_default().into());

        // target, already
        let target = Self::target(&st);
        api.set_has_target(target.is_some());
        api.set_target_label(target.as_ref().map(|t| format!("{}/{}", t.owner, t.repo)).unwrap_or_default().into());
        let already = target.as_ref().and_then(|t| existing.get(&t.key()));
        api.set_already(already.map(|p| format!("{}\\{}", section_label(p.section), p.folder)).unwrap_or_default().into());

        // BranchInput's suggestions
        let typed = api.get_branch().to_string();
        let bq = typed.trim().to_lowercase();
        let matches: Vec<&String> = st.branch_options.iter().filter(|o| bq.is_empty() || o.to_lowercase().contains(&bq)).take(8).collect();
        let icon = app.global::<ui::Icons>().get_git_branch();
        api.set_branch_current(matches.iter().position(|m| **m == typed).map(|i| i as i32).unwrap_or(-1));
        api.set_branch_matches(convert::model(matches.iter().map(|m| ui::ComboItem { label: m.as_str().into(), icon: icon.clone() }).collect()));

        // New
        let new_name = api.get_new_name().to_string();
        api.set_new_name_ok(!new_name.trim().is_empty());
        api.set_show_new_folder(!st.auto_folder.is_empty() && st.auto_folder != new_name.trim());

        // Import
        api.set_has_import(st.imp.is_some());
        api.set_import(st.imp.as_ref().map(convert::import_inspection).unwrap_or_default());
        let imp_name = api.get_import_name().to_string();
        api.set_import_name_ok(!imp_name.trim().is_empty());
        let label = match &st.imp {
            Some(i) => match &i.remote {
                Some(r) => format!("{}/{}", r.owner, r.repo),
                None if !imp_name.is_empty() => imp_name.clone(),
                None => i.folder.clone(),
            },
            None => String::new(),
        };
        api.set_import_label(label.into());
    }

    // ------------------------------------------------------------------ open / close / tabs

    /// App.open-add-project(tab): a fresh dialog (React mounts a new one each time).
    fn open(self: &Rc<Self>, tab: &str) {
        let Some((ctx, app)) = self.app() else { return };
        let api = app.global::<AddProjectApi>();
        if api.get_open() {
            return;
        }
        #[cfg(any(debug_assertions, feature = "drive"))]
        fake::sign_in(&ctx);
        let login = Self::account(&ctx).map(|a| a.login);
        let cached = {
            let mut cache = self.cache.borrow_mut();
            if cache.as_ref().is_some_and(|(l, _)| Some(l) != login.as_ref()) {
                *cache = None;
            }
            cache.as_ref().map(|(_, r)| r.clone())
        };
        {
            let mut st = self.st.borrow_mut();
            // A fresh state, but the request counters carry on: a search or branch list still
            // on its way from the last opening mustn't pass for this one's.
            *st = State {
                session: st.session + 1,
                search_gen: st.search_gen + 1,
                branch_gen: st.branch_gen + 1,
                tab: tab.to_string(),
                owner: "all".into(),
                repos: cached,
                ..Default::default()
            };
        }
        self.parse_timer.stop();
        self.search_timer.stop();
        api.set_tab(tab.into());
        api.set_busy(false);
        api.set_progress_label("Starting…".into());
        api.set_progress_value(-1.0);
        api.set_branch_overhang(0.0);
        api.set_section("projects".into());
        api.set_history("full".into());
        api.set_recurse_submodules(true);
        api.set_init_git(true);
        api.set_skip_regenerable(true);
        api.set_folder(SharedString::new());
        api.set_display_name(SharedString::new());
        api.set_filter(SharedString::new());
        api.set_query(SharedString::new());
        api.set_branch(SharedString::new());
        api.set_new_name(SharedString::new());
        api.set_import_name(SharedString::new());
        self.push();
        api.set_open(true);
        layers::open_modal(&app, &api.get_layers());
        self.load_repos_once();
        self.parse_soon();
        self.search_effect();
        self.new_name_effect();
        self.push();
    }

    /// onClose (guardedClose: not while a job runs).
    fn close(&self) {
        if self.st.borrow().busy {
            return;
        }
        self.hide();
    }

    fn hide(&self) {
        self.st.borrow_mut().session += 1;
        self.parse_timer.stop();
        self.search_timer.stop();
        if let Some((_, app)) = self.app() {
            let api = app.global::<AddProjectApi>();
            api.set_open(false);
            layers::show(&app, &api.get_layers(), false, Exit::Modal);
        }
    }

    /// Tabs onChange: setTab(t); setFolder(""); setDisplayName(""); setCats([]).
    fn set_tab(self: &Rc<Self>, tab: &str) {
        let Some((_, app)) = self.app() else { return };
        let api = app.global::<AddProjectApi>();
        {
            let mut st = self.st.borrow_mut();
            st.tab = tab.to_string();
            st.cats.clear();
        }
        api.set_tab(tab.into());
        api.set_folder(SharedString::new());
        api.set_display_name(SharedString::new());
        self.target_changed();
        self.load_repos_once();
        self.parse_soon();
        self.search_effect();
        self.new_name_effect();
        self.push();
    }

    /// openSettings(tab): this dialog closes, Settings opens on that tab.
    fn open_settings(&self, tab: &str) {
        let Some((_, app)) = self.app() else { return };
        self.hide();
        app.global::<App>().invoke_open_settings(tab.into());
    }

    /// The account appeared (or changed) while the dialog is open: `mine` changed, and the
    /// repo list may load now.
    fn account_changed(self: &Rc<Self>) {
        let Some((ctx, _)) = self.app() else { return };
        if ctx.account().is_some() {
            let login = Self::account(&ctx).map(|a| a.login);
            let mut cache = self.cache.borrow_mut();
            if cache.as_ref().is_some_and(|(l, _)| Some(l) != login.as_ref()) {
                *cache = None;
            }
        }
        let target = Self::target(&self.st.borrow());
        if target.is_some() {
            self.folder_defaults(target.as_ref());
        }
        self.load_repos_once();
        self.push();
    }

    // ------------------------------------------------------------------ effects

    /// [tOwner, tRepo] (and `mine`): runs the branch and folder effects when the repo to
    /// clone changes.
    fn target_changed(self: &Rc<Self>) {
        let target = Self::target(&self.st.borrow());
        let key = target.as_ref().map(|t| (t.owner.clone(), t.repo.clone()));
        if self.st.borrow().target_key == key {
            return;
        }
        self.st.borrow_mut().target_key = key;
        self.load_branches(target.as_ref());
        self.folder_defaults(target.as_ref());
    }

    /// Branch suggestions for the repo being cloned (GitHub repos only).
    fn load_branches(self: &Rc<Self>, target: Option<&RepoRef>) {
        let Some((ctx, app)) = self.app() else { return };
        app.global::<AddProjectApi>().set_branch(SharedString::new());
        let token = {
            let mut st = self.st.borrow_mut();
            st.branch_options.clear();
            st.branch_gen += 1;
            st.branch_gen
        };
        let Some(t) = target.filter(|t| !t.owner.is_empty() && t.host == "github.com") else { return };
        let (owner, repo) = (t.owner.clone(), t.repo.clone());
        let me = Rc::downgrade(self);
        ctx.bridge.run(
            move |h| async move { h.github_branches(&owner, &repo).await },
            move |res| {
                let Some(me) = me.upgrade() else { return };
                if let Ok(b) = res {
                    let mut st = me.st.borrow_mut();
                    if st.branch_gen != token {
                        return;
                    }
                    st.branch_options = b;
                    drop(st);
                    me.push();
                }
            },
        );
    }

    /// Others' repos default to Reference and to the latest commit only (code you keep to
    /// read); yours to Projects with the full history. The folder name defaults to
    /// Owner__Repo.
    fn folder_defaults(&self, target: Option<&RepoRef>) {
        let Some((ctx, app)) = self.app() else { return };
        let api = app.global::<AddProjectApi>();
        let Some(t) = target.filter(|t| !t.owner.is_empty()) else {
            self.st.borrow_mut().auto_folder.clear();
            return;
        };
        let own = Self::mine(&ctx).contains(&t.owner.to_lowercase());
        api.set_section(if own { "projects" } else { "reference" }.into());
        api.set_history(if own { "full" } else { "shallow" }.into());
        self.st.borrow_mut().auto_folder = ctx.hangar().suggest_folder_name(&format!("{}__{}", t.owner, t.repo));
    }

    /// Refresh your repos once each time the dialog is opened (the cached list shows
    /// meanwhile).
    fn load_repos_once(self: &Rc<Self>) {
        let Some((ctx, _)) = self.app() else { return };
        {
            let mut st = self.st.borrow_mut();
            if st.tab != "github" || Self::account(&ctx).is_none() || st.loaded_once {
                return;
            }
            st.loaded_once = true;
        }
        self.load_repos();
    }

    /// loadRepos: reload your repos from GitHub; the current list stays visible meanwhile.
    fn load_repos(self: &Rc<Self>) {
        let Some((ctx, _)) = self.app() else { return };
        let Some(login) = Self::account(&ctx).map(|a| a.login) else { return };
        self.st.borrow_mut().repos_loading = true;
        self.push();
        let session = self.session();
        let me = Rc::downgrade(self);
        let done = move |res: core::AppResult<Vec<GhRepo>>| {
            let Some(me) = me.upgrade() else { return };
            if let Ok(r) = &res {
                *me.cache.borrow_mut() = Some((login, r.clone()));
            }
            if me.session() != session {
                return;
            }
            let toast = {
                let mut st = me.st.borrow_mut();
                st.repos_loading = false;
                match res {
                    Ok(r) => {
                        st.repos = Some(r);
                        st.repos_err = None;
                        None
                    }
                    // Keep showing the list we have; only show the error in place of a
                    // missing list.
                    Err(e) if st.repos.is_some() => Some(format!("Couldn't refresh your repos: {e}")),
                    Err(e) => {
                        st.repos_err = Some(e.to_string());
                        None
                    }
                }
            };
            if let (Some(t), Some(ctx)) = (toast, me.ctx.upgrade()) {
                ctx.toast_error(t);
            }
            me.push();
        };
        #[cfg(any(debug_assertions, feature = "drive"))]
        if fake::enabled() {
            ctx.bridge.background(fake::list_repos, done);
            return;
        }
        ctx.bridge.run(|h| async move { h.github_list_repos().await }, done);
    }

    /// [urlInput, tab]: found = null, then parseRepo(urlInput) after 150 ms.
    fn parse_soon(self: &Rc<Self>) {
        if self.st.borrow().tab != "url" {
            self.parse_timer.stop();
            return;
        }
        self.st.borrow_mut().found = None;
        self.target_changed();
        let me = Rc::downgrade(self);
        self.parse_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(150), move || {
            let Some(me) = me.upgrade() else { return };
            let Some((ctx, app)) = me.app() else { return };
            let parsed = ctx.hangar().parse_repo(&app.global::<AddProjectApi>().get_query());
            let changed = me.st.borrow().parsed != parsed;
            if !changed {
                return;
            }
            me.st.borrow_mut().parsed = parsed;
            me.search_effect();
            me.target_changed();
            me.push();
        });
    }

    /// [query, parsed, tab, searchNonce]: anything that isn't owner/repo or a URL is a
    /// GitHub search, 450 ms after the last change.
    fn search_effect(self: &Rc<Self>) {
        let Some((_, app)) = self.app() else { return };
        let query = app.global::<AddProjectApi>().get_query().trim().to_string();
        let token = {
            let mut st = self.st.borrow_mut();
            st.search_gen += 1;
            if st.tab != "url" || st.parsed.is_some() || query.chars().count() < 2 {
                st.results = None;
                st.search_err = None;
                // (React leaves `searching` on here when a search was in flight.)
                st.searching = false;
                drop(st);
                self.search_timer.stop();
                return;
            }
            st.search_gen
        };
        let me = Rc::downgrade(self);
        self.search_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(450), move || {
            let Some(me) = me.upgrade() else { return };
            let Some((ctx, _)) = me.app() else { return };
            me.st.borrow_mut().searching = true;
            me.push();
            let q = query.clone();
            let weak = Rc::downgrade(&me);
            ctx.bridge.run(
                move |h| async move { h.github_search(&q).await },
                move |res| {
                    let Some(me) = weak.upgrade() else { return };
                    {
                        let mut st = me.st.borrow_mut();
                        if st.search_gen != token {
                            return;
                        }
                        match res {
                            Ok(r) => {
                                st.results = Some(r);
                                st.search_err = None;
                            }
                            Err(e) => {
                                st.results = None;
                                st.search_err = Some(e.to_string());
                            }
                        }
                        st.searching = false;
                    }
                    me.push();
                },
            );
        });
    }

    /// [newName, tab]: the folder a new project gets.
    fn new_name_effect(&self) {
        let Some((ctx, app)) = self.app() else { return };
        if self.st.borrow().tab != "new" {
            return;
        }
        let name = app.global::<AddProjectApi>().get_new_name().to_string();
        let auto = if name.trim().is_empty() { String::new() } else { ctx.hangar().suggest_folder_name(&name) };
        self.st.borrow_mut().auto_folder = auto;
    }

    // ------------------------------------------------------------------ jobs

    /// run(): a job id, busy (the dialog locks), a registered job that closing the window
    /// warns about and can cancel. Returns what the job needs: the context, its id, the
    /// guard (drop it when done) and the workspace root.
    fn begin(&self, label: String) -> Option<(Rc<Ctx>, String, JobGuard, String)> {
        let (ctx, app) = self.app()?;
        let root = ctx.workspace()?.root;
        let job_id = bridge::new_job_id();
        let h = ctx.bridge.hangar.clone();
        let id = job_id.clone();
        let guard = ctx.jobs.start(label, Some(Box::new(move || h.cancel_job(&id))));
        {
            let mut st = self.st.borrow_mut();
            st.busy = true;
            st.job_id = Some(job_id.clone());
        }
        let api = app.global::<AddProjectApi>();
        api.set_progress_label("Starting…".into());
        api.set_progress_value(-1.0);
        api.set_busy(true);
        Some((ctx, job_id, guard, root))
    }

    /// run()'s finally: end the job, unlock.
    fn end(&self, guard: JobGuard) {
        drop(guard);
        {
            let mut st = self.st.borrow_mut();
            st.busy = false;
            st.job_id = None;
        }
        if let Some((_, app)) = self.app() {
            app.global::<AddProjectApi>().set_busy(false);
        }
    }

    /// The values sharedFields() collects.
    fn shared(&self) -> Option<(Section, Vec<String>, Option<String>)> {
        let (_, app) = self.app()?;
        let api = app.global::<AddProjectApi>();
        let display = api.get_display_name().trim().to_string();
        Some((section_of(&api.get_section()), self.st.borrow().cats.clone(), (!display.is_empty()).then_some(display)))
    }

    fn do_clone(self: &Rc<Self>) {
        let Some(t) = Self::target(&self.st.borrow()) else { return };
        let Some((_, app)) = self.app() else { return };
        let api = app.global::<AddProjectApi>();
        let Some((section, categories, display_name)) = self.shared() else { return };
        let opt = |s: SharedString| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        let args = core::CloneArgs {
            input: format!("{}/{}/{}", t.host, t.owner, t.repo),
            section,
            categories,
            recurse_submodules: api.get_recurse_submodules(),
            folder: opt(api.get_folder()),
            display_name,
            branch: opt(api.get_branch()),
            shallow: api.get_history() == "shallow",
        };
        let Some((ctx, job_id, guard, root)) = self.begin(format!("Cloning {}/{}", t.owner, t.repo)) else { return };
        let me = Rc::downgrade(self);
        ctx.bridge.run(
            move |h| async move { h.clone_repo(&root, &job_id, args).await },
            move |res| {
                let Some(me) = me.upgrade() else { return };
                me.end(guard);
                let Some(ctx) = me.ctx.upgrade() else { return };
                match res {
                    Ok(entry) => {
                        ctx.toast(ToastKind::Ok, format!("Cloned into {}\\{}", section_label(entry.section), entry.folder));
                        me.added(&ctx, entry);
                    }
                    Err(e) => ctx.toast_error(e),
                }
            },
        );
    }

    fn do_create(self: &Rc<Self>) {
        let Some((_, app)) = self.app() else { return };
        let api = app.global::<AddProjectApi>();
        let name = api.get_new_name().to_string();
        let Some((section, categories, _)) = self.shared() else { return };
        let args = core::NewProjectArgs { name: name.clone(), section, init_git: api.get_init_git(), categories };
        let Some((ctx, _job_id, guard, root)) = self.begin(format!("Creating {}", name.trim())) else { return };
        let me = Rc::downgrade(self);
        ctx.bridge.blocking(
            move |h| h.create_project(&root, args),
            move |res| {
                let Some(me) = me.upgrade() else { return };
                me.end(guard);
                let Some(ctx) = me.ctx.upgrade() else { return };
                match res {
                    Ok(entry) => {
                        ctx.toast(ToastKind::Ok, format!("Created {}\\{}", section_label(entry.section), entry.folder));
                        me.added(&ctx, entry);
                    }
                    Err(e) => ctx.toast_error(e),
                }
            },
        );
    }

    /// chooseImport: the folder picker, then inspect_import.
    fn choose_import(self: &Rc<Self>) {
        let Some((ctx, app)) = self.app() else { return };
        let me = Rc::downgrade(self);
        let session = self.session();
        let bridge = ctx.bridge.clone();
        let picked = move |dir: Option<String>| {
            let Some(dir) = dir else { return };
            bridge.blocking(
                move |h| h.inspect_import(&dir),
                move |res| {
                    let Some(me) = me.upgrade() else { return };
                    let Some((ctx, app)) = me.app() else { return };
                    if me.session() != session {
                        return;
                    }
                    match res {
                        Ok(i) => {
                            let api = app.global::<AddProjectApi>();
                            api.set_import_name(i.suggested_name.clone().into());
                            let theirs = i.remote.as_ref().is_some_and(|r| !Self::mine(&ctx).contains(&r.owner.to_lowercase()));
                            api.set_section(if theirs { "reference" } else { "projects" }.into());
                            me.st.borrow_mut().imp = Some(i);
                            me.push();
                        }
                        Err(e) => ctx.toast_error(e),
                    }
                },
            );
        };
        // Debug builds: HANGAR_PICK_FOLDER stands in for the native picker (scripted checks).
        #[cfg(debug_assertions)]
        if let Ok(dir) = std::env::var("HANGAR_PICK_FOLDER") {
            picked(Some(dir));
            return;
        }
        crate::platform::pick_folder(&ctx.bridge, &app, "Choose a folder to import", picked);
    }

    fn do_import(self: &Rc<Self>) {
        let Some(imp) = self.st.borrow().imp.clone() else { return };
        let Some((_, app)) = self.app() else { return };
        let api = app.global::<AddProjectApi>();
        let Some((section, categories, display_name)) = self.shared() else { return };
        let args = core::ImportArgs {
            source: imp.path.clone(),
            section,
            name: api.get_import_name().to_string(),
            display_name,
            categories,
            skip_regenerable: api.get_skip_regenerable(),
        };
        let Some((ctx, job_id, guard, root)) = self.begin(format!("Importing {}", imp.folder)) else { return };
        let me = Rc::downgrade(self);
        ctx.bridge.run(
            move |h| async move { h.import_project(&root, &job_id, args).await },
            move |res| {
                let Some(me) = me.upgrade() else { return };
                me.end(guard);
                let Some(ctx) = me.ctx.upgrade() else { return };
                match res {
                    Ok(res) => {
                        if let Some((_, app)) = me.app() {
                            app.global::<AddProjectApi>().set_report(convert::import_report(&res.report));
                        }
                        let r = &res.report;
                        let skipped = if r.skipped_dirs.is_empty() { String::new() } else { format!(" Skipped {} rebuildable folder(s).", r.skipped_dirs.len()) };
                        let links = if r.skipped_links.is_empty() { String::new() } else { format!(" {} link(s) weren't copied.", r.skipped_links.len()) };
                        ctx.toast(ToastKind::Ok, format!("Imported {} files ({}).{skipped}{links}", group(r.files), convert::fmt_bytes(r.bytes as f64)));
                        me.added(&ctx, res.project);
                    }
                    Err(e) => ctx.toast_error(e),
                }
            },
        );
    }

    fn cancel_job(&self) {
        let Some((ctx, _)) = self.app() else { return };
        if let Some(id) = self.st.borrow().job_id.clone() {
            ctx.hangar().cancel_job(&id);
        }
    }

    /// onAdded(p): close, show p's section, put p in the list (replace) and select it.
    fn added(&self, ctx: &Rc<Ctx>, entry: core::workspace::ProjectEntry) {
        let Some(app) = ctx.app() else { return };
        self.hide();
        let mut list: Vec<core::workspace::ProjectEntry> = ctx.projects().into_iter().filter(|p| p.path != entry.path).collect();
        list.push(entry.clone());
        // sortByName: projectTitle, case-insensitive
        list.sort_by_cached_key(|p| convert::project_titles(p).0.to_lowercase());
        ctx.set_projects(list);
        // The workspace area's own handlers: setView({ kind: "section", ... }), then select.
        let ws = app.global::<ui::WorkspaceApi>();
        ws.invoke_set_view(ui::ViewRef { kind: ui::ViewKind::Section, section: convert::section(entry.section), category: SharedString::new() });
        ws.invoke_select(entry.path.into());
    }
}

/// A repo item was clicked: the search box loses the focus.
fn api_clicked(d: &Dialog) {
    if let Some((_, app)) = d.app() {
        let api = app.global::<AddProjectApi>();
        api.set_item_clicks(api.get_item_clicks().wrapping_add(1));
    }
}

pub fn install(ctx: &Rc<Ctx>) {
    let Some(app) = ctx.app() else { return };
    let api = app.global::<AddProjectApi>();
    let d = Rc::new(Dialog {
        ctx: Rc::downgrade(ctx),
        st: RefCell::new(State::default()),
        parse_timer: slint::Timer::default(),
        search_timer: slint::Timer::default(),
        cache: RefCell::new(None),
    });

    // The window's callbacks own the dialog's state (strong references: it lives as long as
    // the window); its timers and async completions only hold weak ones.

    // React keeps repoCache in WorkspaceScreen (keyed by the workspace) and Settings' setAccount
    // clears it: drop it on a sign-in / sign-out there and when the workspace changes.
    let dd = Rc::downgrade(&d);
    ctx.on_account_replaced(move || {
        if let Some(d) = dd.upgrade() {
            *d.cache.borrow_mut() = None;
        }
    });
    let dd = Rc::downgrade(&d);
    ctx.on_workspace_change(move |_| {
        if let Some(d) = dd.upgrade() {
            *d.cache.borrow_mut() = None;
        }
    });

    // App.open-add-project(tab): Ctrl+N, the sidebar's Add project, the empty list.
    let dd = d.clone();
    app.global::<App>().on_open_add_project(move |tab| dd.open(&tab));

    // Job progress of the running clone / import. The bridge's listeners are the process's, so
    // this one holds the dialog weakly: it goes with its window.
    let dd = Rc::downgrade(&d);
    ctx.bridge.on_event(move |e| {
        let core::Event::JobProgress(p) = e else { return };
        let Some(d) = dd.upgrade() else { return };
        if d.st.borrow().job_id.as_deref() != Some(p.job_id.as_str()) {
            return;
        }
        if let Some((_, app)) = d.app() {
            let api = app.global::<AddProjectApi>();
            api.set_progress(convert::job_progress(p));
            api.set_progress_label(progress_label(&p.progress).into());
            api.set_progress_value(progress_value(&p.progress));
        }
    });

    macro_rules! on {
        ($setter:ident, |$d:ident $(, $arg:ident)*| $body:expr) => {{
            let $d = d.clone();
            api.$setter(move |$($arg),*| {
                $body;
            });
        }};
    }

    on!(on_close, |d| d.close());
    on!(on_set_tab, |d, tab| d.set_tab(&tab));
    on!(on_account_changed, |d| d.account_changed());
    on!(on_refresh_repos, |d| d.load_repos());
    on!(on_filter_edited, |d, _t| d.push());
    on!(on_set_owner, |d, owner| {
        d.st.borrow_mut().owner = owner.to_string();
        d.push();
    });
    on!(on_pick, |d, name| {
        api_clicked(&d);
        let r = d.st.borrow().repos.as_ref().and_then(|l| l.iter().find(|r| r.full_name == name.as_str()).cloned());
        d.st.borrow_mut().pick = r;
        d.target_changed();
        d.push();
    });
    on!(on_found, |d, name| {
        api_clicked(&d);
        let r = d.st.borrow().results.as_ref().and_then(|l| l.iter().find(|r| r.full_name == name.as_str()).cloned());
        d.st.borrow_mut().found = r;
        d.target_changed();
        d.push();
    });
    on!(on_query_edited, |d, _t| {
        d.parse_soon();
        d.search_effect();
        d.push();
    });
    on!(on_search_again, |d| {
        d.search_effect();
        d.push();
    });
    on!(on_toggle_category, |d, id| {
        {
            let mut st = d.st.borrow_mut();
            if let Some(i) = st.cats.iter().position(|c| c == id.as_str()) {
                st.cats.remove(i);
            } else {
                st.cats.push(id.to_string());
            }
        }
        d.push();
    });
    on!(on_branch_edited, |d, _t| d.push());
    on!(on_new_name_edited, |d, _t| {
        d.new_name_effect();
        d.push();
    });
    on!(on_import_name_edited, |d, _t| d.push());
    on!(on_clone, |d| d.do_clone());
    on!(on_create, |d| d.do_create());
    on!(on_choose_import, |d| d.choose_import());
    on!(on_start_import, |d| d.do_import());
    on!(on_cancel_job, |d| d.cancel_job());
    on!(on_open_settings, |d, tab| d.open_settings(&tab));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(stage: &str, current: u64, total: u64, bytes: u64, detail: Option<&str>) -> core::git::JobProgress {
        core::git::JobProgress { stage: stage.into(), current, total, bytes, detail: detail.map(String::from) }
    }

    #[test]
    fn counts_are_grouped_in_threes() {
        assert_eq!(group(0), "0");
        assert_eq!(group(999), "999");
        assert_eq!(group(1000), "1,000");
        assert_eq!(group(12345), "12,345");
        assert_eq!(group(1234567), "1,234,567");
    }

    #[test]
    fn a_job_says_what_it_is_doing() {
        assert_eq!(progress_label(&progress("receiving", 1200, 3400, 2 * 1024 * 1024, None)), "Downloading objects 1,200 / 3,400 · 2.0 MB");
        assert_eq!(
            progress_label(&progress("receiving", 5, 10, 512, Some("libs/engine"))),
            "Downloading objects 5 / 10 · 512 B (libs/engine)",
            "a submodule's download names it"
        );
        assert_eq!(progress_label(&progress("receiving", 0, 0, 0, Some(""))), "Downloading objects · 0 B", "no total yet, and an empty detail adds nothing");
        assert_eq!(progress_label(&progress("resolving", 10, 20, 0, None)), "Resolving deltas 10 / 20");
        assert_eq!(progress_label(&progress("checkout", 3, 4, 0, Some("ignored"))), "Checking out files 3 / 4");
        assert_eq!(progress_label(&progress("submodule", 0, 0, 0, Some("libs/engine"))), "Submodule libs/engine");
        assert_eq!(progress_label(&progress("connecting", 0, 0, 0, None)), "Asking the remote for its default branch…");
        assert_eq!(progress_label(&progress("copying", 1, 2000, 15 * 1024, None)), "Copying files 1 / 2,000 · 15 KB");
        assert_eq!(progress_label(&progress("something new", 1, 2, 3, None)), "something new", "an unknown stage shows as it came");
    }

    #[test]
    fn the_progress_bar_runs_from_nothing_to_full() {
        assert_eq!(progress_value(&progress("receiving", 0, 0, 0, None)), -1.0, "no total: the bar only shows that something runs");
        assert_eq!(progress_value(&progress("receiving", 0, 3, 0, None)), 0.0);
        assert_eq!(progress_value(&progress("receiving", 1, 3, 0, None)), 0.33);
        assert_eq!(progress_value(&progress("receiving", 3, 3, 0, None)), 1.0);
        assert_eq!(progress_value(&progress("receiving", 7, 3, 0, None)), 1.0, "never past full");
    }

    #[test]
    fn a_repo_is_the_same_whatever_the_capitals() {
        assert_eq!(remote_key("GitHub.com", "Yoinky-Prj", "Hangar"), remote_key("github.com", "yoinky-prj", "hangar"));
        assert_ne!(remote_key("github.com", "a", "b"), remote_key("gitlab.com", "a", "b"));
        assert_eq!(section_of("reference"), Section::Reference);
        assert_eq!(section_of("projects"), Section::Projects);
        assert_eq!(section_of(""), Section::Projects, "anything else is Projects");
    }
}
