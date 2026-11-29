//! What React derives while rendering (WorkspaceScreen's `shown`, ProjectList's rows, the
//! Sidebar's counts, the panels' props), computed from the area's state into WorkspaceApi.
//!
//! Slint compares models by identity, so the converted structs are cached (statuses and
//! submodules once per load, projects once per list change) and a row is only written back
//! when something in it changed: rows keep their hover state while statuses stream in.

use std::collections::HashMap;

use hangar_core as core;
use slint::{ComponentHandle, Model, ModelRc};

use super::{State, Ws};
use crate::convert;
use crate::ui::{
    self, CatToggle, DetailKind, DetailView, ListRow, RowKind, Section, Sort, StatusState, SubIssues, SubItem, Theme, ViewCounts, ViewKind,
    ViewRef, WorkspaceApi,
};

type Project = core::workspace::ProjectEntry;
type GitStatus = core::git::GitStatus;
type SubmoduleInfo = core::git::SubmoduleInfo;

// ---------------------------------------------------------------- Sidebar.tsx

/// viewFilter(v)
pub fn in_view(p: &Project, v: &ViewRef) -> bool {
    use core::meta::Section as S;
    match v.kind {
        ViewKind::All => p.section != S::Archive,
        ViewKind::Section => convert::section(p.section) == v.section,
        ViewKind::Category => p.section != S::Archive && p.meta.as_ref().is_some_and(|m| m.categories.iter().any(|c| c.as_str() == v.category.as_str())),
        ViewKind::Unmanaged => !p.managed,
    }
}

/// viewLabel(v, categories)
pub fn view_label(v: &ViewRef, cats: &[core::workspace::Category]) -> String {
    match v.kind {
        ViewKind::All => "All active".into(),
        ViewKind::Section => section_label(v.section).into(),
        ViewKind::Category => cats.iter().find(|c| c.id == v.category.as_str()).map(|c| c.name.clone()).unwrap_or("Category".into()),
        ViewKind::Unmanaged => "Not managed yet".into(),
    }
}

/// WorkspaceScreen viewTitle(v): the view title's tooltip (its folder when it is one).
pub fn view_title(v: &ViewRef, root: &str) -> String {
    let sep = if root.contains('\\') { "\\" } else { "/" };
    let dir = |name: &str| format!("{}{sep}{name}", root.trim_end_matches(['\\', '/']));
    match v.kind {
        ViewKind::Section => dir(match v.section {
            Section::Projects => "Projects",
            Section::Reference => "Reference",
            Section::Archive => ".archive",
        }),
        ViewKind::All => format!("Projects and Reference in {root}"),
        ViewKind::Category => "A category: a tag on projects, not a folder".into(),
        ViewKind::Unmanaged => "Folders in this workspace without Hangar metadata".into(),
    }
}

/// SECTION_LABEL
pub fn section_label(s: Section) -> &'static str {
    match s {
        Section::Projects => "Projects",
        Section::Reference => "Reference",
        Section::Archive => "Archive",
    }
}

// ---------------------------------------------------------------- util.ts

/// projectTitle(p)
pub fn title(p: &Project) -> String {
    convert::project_titles(p).0
}

/// sortByName: localeCompare with sensitivity "base" (case-insensitive), stable.
pub fn sort_by_name(list: &mut [Project]) {
    list.sort_by_cached_key(|p| title(p).to_lowercase());
}

/// activityOf(p, s): the last commit, else the folder's modified time (ms).
fn activity_of(p: &Project, s: Option<&GitStatus>) -> i64 {
    s.and_then(|s| s.last_commit.as_ref()).and_then(|c| c.time).or(p.modified).map(|t| t.timestamp_millis()).unwrap_or(0)
}

fn when_of(p: &Project, s: Option<&GitStatus>) -> String {
    s.and_then(|s| s.last_commit.as_ref()).and_then(|c| c.time).or(p.modified).map(|t| t.to_rfc3339()).unwrap_or_default()
}

fn iso(t: &Option<chrono::DateTime<chrono::Utc>>) -> String {
    t.map(|t| t.to_rfc3339()).unwrap_or_default()
}

/// relTime of an optional time
pub fn ago(t: &Option<chrono::DateTime<chrono::Utc>>) -> String {
    convert::rel_time(&iso(t))
}

/// fmtDate(iso): `toLocaleString()` in en-US, as WebView2 shows it ("11/27/2026, 3:25:54 PM").
pub fn fmt_date(t: &chrono::DateTime<chrono::Utc>) -> String {
    let l = t.with_timezone(&chrono::Local);
    l.format("%-m/%-d/%Y, %-I:%M:%S\u{202f}%p").to_string()
}

/// util.ts subIssues(list) (None for no list or an empty one)
pub fn sub_issues(list: Option<&Vec<SubmoduleInfo>>) -> Option<SubIssues> {
    let list = list.filter(|l| !l.is_empty())?;
    let mut r = SubIssues { total: list.len() as i32, ..Default::default() };
    for s in list {
        if !s.initialized {
            r.missing += 1;
            continue;
        }
        if s.moved {
            r.moved += 1;
        }
        if s.status.as_ref().is_some_and(|s| convert::uncommitted(s) > 0) {
            r.changed += 1;
        }
        if s.status.as_ref().is_some_and(|s| s.unpushed > 0) {
            r.unpushed += 1;
        }
    }
    Some(r)
}

pub fn has_sub_issues(i: &Option<SubIssues>) -> bool {
    i.as_ref().is_some_and(|i| i.changed + i.unpushed + i.moved + i.missing > 0)
}

/// DetailPanel.tsx pullBlocker(s)
pub fn pull_blocker(s: Option<&GitStatus>) -> Option<String> {
    let Some(s) = s else { return Some("Reading repo…".into()) };
    if s.remotes.is_empty() {
        return Some("This repo has no remote.".into());
    }
    if s.unborn {
        return Some("This repo has no commits yet.".into());
    }
    if s.detached {
        return Some("Detached HEAD: put it on a branch first.".into());
    }
    if s.upstream.is_none() {
        return Some(format!("{} has no upstream branch.", s.branch.as_deref().unwrap_or("This branch")));
    }
    None
}

/// ProjectList.tsx headLabel(s, commit)
fn head_label(s: Option<&GitStatus>, commit: Option<&str>) -> String {
    let Some(s) = s else { return String::new() };
    if let Some(b) = &s.branch {
        return format!(" · {b}");
    }
    if s.detached {
        return match commit {
            Some(c) => format!(" · @ {c}"),
            None => " · detached".into(),
        };
    }
    String::new()
}

/// DetailPanel.tsx subSummary(sm)
fn sub_summary(sm: &SubmoduleInfo) -> String {
    if !sm.initialized {
        return "not checked out".into();
    }
    let Some(s) = &sm.status else { return "can't read".into() };
    let n = convert::uncommitted(s);
    let head = match (&s.branch, s.detached) {
        (Some(b), _) => b.clone(),
        (None, true) => format!("detached @ {}", sm.checked_out.as_deref().unwrap_or("?")),
        _ => String::new(),
    };
    let parts = [
        head,
        if n > 0 { format!("{n} changed") } else { String::new() },
        if s.unpushed > 0 { format!("{} unpushed", s.unpushed) } else { String::new() },
        if sm.moved { "moved".into() } else { String::new() },
    ];
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// The "subs" pill of StatusBadges: its title, and whether it is warn.
fn subs_pill(i: &Option<SubIssues>) -> (String, bool) {
    let Some(i) = i else { return (String::new(), false) };
    let mut parts = Vec::new();
    if i.changed > 0 {
        parts.push(format!("{} changed", i.changed));
    }
    if i.unpushed > 0 {
        parts.push(format!("{} unpushed", i.unpushed));
    }
    if i.moved > 0 {
        parts.push(format!("{} moved", i.moved));
    }
    if i.missing > 0 {
        parts.push(format!("{} not checked out", i.missing));
    }
    if parts.is_empty() {
        return (String::new(), false);
    }
    (format!("Submodules: {}", parts.join(" · ")), i.changed > 0 || i.unpushed > 0)
}

/// repoWebUrl(r)
pub fn repo_web_url(r: &core::naming::RepoRef) -> String {
    format!("https://{}/{}/{}", r.host, r.owner, r.repo)
}

// ---------------------------------------------------------------- caches

/// The converted form of a project, a status or a submodule list, made once per change.
#[derive(Default)]
pub struct Cache {
    projects: HashMap<String, ui::ProjectEntry>,
    project_src: HashMap<String, String>,
    cats: HashMap<String, (Vec<ui::Category>, [ModelRc<ui::Category>; 3])>,
    counts_cats: (Vec<i32>, ModelRc<i32>),
    detail_cats: (Vec<CatToggle>, ModelRc<CatToggle>),
    detail_subs: (Vec<SubItem>, ModelRc<SubItem>),
    pub summary: super::summary::Cache,
}

impl Cache {
    fn project(&mut self, p: &Project) -> ui::ProjectEntry {
        let src = format!("{p:?}");
        if self.project_src.get(&p.path) != Some(&src) {
            self.projects.insert(p.path.clone(), convert::project(p));
            self.project_src.insert(p.path.clone(), src);
        }
        self.projects[&p.path].clone()
    }

    /// The row's categories, its first 2 (chips) and first 4 (dots), as stable models.
    fn cats(&mut self, key: &str, list: Vec<ui::Category>) -> [ModelRc<ui::Category>; 3] {
        if let Some((prev, models)) = self.cats.get(key)
            && *prev == list
        {
            return models.clone();
        }
        let models = [
            convert::model(list.clone()),
            convert::model(list.iter().take(2).cloned().collect()),
            convert::model(list.iter().take(4).cloned().collect()),
        ];
        self.cats.insert(key.to_string(), (list, models.clone()));
        models
    }
}

fn stable<T: Clone + PartialEq + 'static>(slot: &mut (Vec<T>, ModelRc<T>), v: Vec<T>) -> ModelRc<T> {
    if slot.0 != v || slot.1.row_count() != v.len() {
        slot.1 = convert::model(v.clone());
        slot.0 = v;
    }
    slot.1.clone()
}

// ---------------------------------------------------------------- rows

/// statuses[path]: its state, both forms of the status, and why it failed (when it did).
fn status_parts(st: &State, path: &str) -> (StatusState, ui::GitStatus, Option<GitStatus>, String) {
    match st.statuses.get(path) {
        None => (StatusState::Loading, ui::GitStatus::default(), None, String::new()),
        Some(slot) => match &slot.core {
            Some(s) => (StatusState::Ok, slot.ui.clone(), Some(s.clone()), String::new()),
            None => (StatusState::Failed, ui::GitStatus::default(), None, slot.error.clone()),
        },
    }
}

fn project_row(st: &mut State, p: &Project, cats: &[core::workspace::Category]) -> ListRow {
    let (state, ui_status, status, status_error) = status_parts(st, &p.path);
    let subs = st.subs.get(&p.path).and_then(|s| s.as_ref()).map(|v| v.iter().map(|s| s.core.clone()).collect::<Vec<_>>());
    let issues = sub_issues(subs.as_ref());
    let (subs_title, subs_warn) = subs_pill(&issues);
    let own: Vec<ui::Category> = p
        .meta
        .as_ref()
        .map(|m| m.categories.iter().filter_map(|id| cats.iter().find(|c| &c.id == id)).map(convert::category).collect())
        .unwrap_or_default();
    let more = own.len().saturating_sub(2);
    let more_title = own.iter().skip(2).map(|c| c.name.to_string()).collect::<Vec<_>>().join(", ");
    let [all, chips, dots] = st.cache.cats(&p.path, own);
    let project = st.cache.project(p);
    ListRow {
        kind: RowKind::Project,
        key: p.path.clone().into(),
        project,
        sub: Default::default(),
        status_state: state,
        status_error: status_error.into(),
        has_subs: status.as_ref().is_some_and(|s| s.submodules > 0),
        expanded: st.expanded.contains(&p.path),
        sub_issues: issues.unwrap_or_default(),
        subs_title: subs_title.into(),
        subs_warn,
        categories: all,
        chips,
        dots,
        more: more as i32,
        more_title: more_title.into(),
        activity: convert::rel_time(&when_of(p, status.as_ref())).into(),
        when: when_of(p, status.as_ref()).into(),
        commit_ago: status.as_ref().map(|s| ago(&s.last_commit.as_ref().and_then(|c| c.time))).unwrap_or_default().into(),
        sub_where: Default::default(),
        sub_head: Default::default(),
        busy: st.busy.get(&p.path).copied().unwrap_or("").into(),
        status: ui_status,
        enter: false,
        leaving: false,
    }
}

fn sub_row(st: &mut State, parent: &Project, sm: &super::Sub) -> ListRow {
    let core = &sm.core;
    let s = core.status.as_ref();
    let where_ = match (&core.remote, &core.url) {
        (Some(r), _) => format!("{}/{}", r.owner, r.repo),
        (None, Some(u)) => u.clone(),
        _ => "submodule".into(),
    };
    let project = st.cache.project(parent);
    ListRow {
        kind: RowKind::Sub,
        key: core.abs_path.clone().into(),
        project,
        sub: sm.ui.clone(),
        status_state: if s.is_some() { StatusState::Ok } else { StatusState::Failed },
        status: sm.ui.status.clone(),
        activity: s.map(|s| ago(&s.last_commit.as_ref().and_then(|c| c.time))).unwrap_or_default().into(),
        commit_ago: s.map(|s| ago(&s.last_commit.as_ref().and_then(|c| c.time))).unwrap_or_default().into(),
        sub_where: where_.into(),
        sub_head: head_label(s, core.checked_out.as_deref()).into(),
        busy: st.busy.get(&core.abs_path).copied().unwrap_or("").into(),
        ..Default::default()
    }
}

/// WorkspaceScreen's `shown`: the view, filtered by the search, sorted.
pub fn shown(st: &State, projects: &[Project], view: &ViewRef, q: &str, sort: Sort, cats: &[core::workspace::Category]) -> Vec<Project> {
    let mut list: Vec<Project> = projects.iter().filter(|p| in_view(p, view)).cloned().collect();
    if !q.is_empty() {
        let cat_name: HashMap<&str, String> = cats.iter().map(|c| (c.id.as_str(), c.name.to_lowercase())).collect();
        list.retain(|p| {
            let mut hay = vec![title(p), p.folder.clone()];
            if let Some(r) = p.meta.as_ref().and_then(|m| m.source.remote.as_ref()) {
                hay.push(format!("{}/{}", r.owner, r.repo));
            }
            for id in p.meta.as_ref().map(|m| m.categories.as_slice()).unwrap_or(&[]) {
                hay.push(cat_name.get(id.as_str()).cloned().unwrap_or_default());
            }
            if let Some(Some(subs)) = st.subs.get(&p.path) {
                hay.extend(subs.iter().map(|s| s.core.path.clone()));
            }
            hay.join(" ").to_lowercase().contains(q)
        });
    }
    match sort {
        Sort::Activity => {
            let act = |p: &Project| activity_of(p, st.statuses.get(&p.path).and_then(|s| s.core.as_ref()));
            list.sort_by_key(|p| std::cmp::Reverse(act(p)));
        }
        Sort::Name => sort_by_name(&mut list),
    }
    list
}

/// The visible rows: each shown project, then its submodules when expanded.
pub fn rows(st: &mut State, shown: &[Project], cats: &[core::workspace::Category]) -> Vec<ListRow> {
    let mut out = Vec::new();
    for p in shown {
        out.push(project_row(st, p, cats));
        if st.expanded.contains(&p.path) {
            let subs: Vec<super::Sub> = st.subs.get(&p.path).and_then(|s| s.clone()).unwrap_or_default();
            for sm in &subs {
                out.push(sub_row(st, p, sm));
            }
        }
    }
    out
}

/// Recompute everything the screen shows from the state.
pub fn refresh(ws: &Ws) {
    let Some(ctx) = ws.ctx.upgrade() else { return };
    let Some(app) = ctx.app() else { return };
    let Some(wsv) = ctx.workspace() else { return };
    let api = app.global::<WorkspaceApi>();
    let projects = ctx.projects();
    let cats = &wsv.config.categories;
    let view = api.get_view();
    let q = api.get_search().trim().to_lowercase();
    let sort = api.get_sort();
    let mut st = ws.st.borrow_mut();
    let st = &mut *st;

    // ---- the list ----
    let shown = shown(st, &projects, &view, &q, sort, cats);
    let total = projects.iter().filter(|p| in_view(p, &view)).count();
    let any_cats = shown.iter().any(|p| p.meta.as_ref().is_some_and(|m| m.categories.iter().any(|id| cats.iter().any(|c| &c.id == id))));
    let rows = rows(st, &shown, cats);
    st.row_keys = rows.iter().map(|r| (r.key.to_string(), r.kind == RowKind::Sub, r.project.path.to_string(), r.has_subs)).collect();
    let (rows, next) = reflow(st, &ws.rows, rows, app.global::<Theme>().get_reflow());
    update_model(&ws.rows, rows);
    if let Some(after) = next {
        // drop the closed rows once they've animated out
        let me = ws.me.clone();
        slint::Timer::single_shot(after, move || {
            if let Some(ws) = me.upgrade() {
                ws.refresh_view();
            }
        });
    }
    api.set_shown_count(shown.len() as i32);
    api.set_total_in_view(total as i32);
    api.set_any_cats(any_cats);
    api.set_search_q(api.get_search().trim().into());
    api.set_view_label(view_label(&view, cats).into());
    api.set_view_tooltip(view_title(&view, &wsv.root).into());
    if view.kind == ViewKind::Category {
        api.set_view_color(cats.iter().find(|c| c.id == view.category.as_str()).map(|c| convert::hex_color(&c.color)).unwrap_or(convert::hex_color("#2563eb")));
    }
    api.set_loading(st.loading);
    api.set_bulk_kind(st.bulk.as_ref().map(|b| b.kind).unwrap_or("").into());
    api.set_bulk_done(st.bulk.as_ref().map(|b| b.done as i32).unwrap_or(0));
    api.set_bulk_total(st.bulk.as_ref().map(|b| b.total as i32).unwrap_or(0));

    // ---- Sidebar counts ----
    use core::meta::Section as S;
    let count = |f: &dyn Fn(&Project) -> bool| projects.iter().filter(|p| f(p)).count() as i32;
    let per_cat: Vec<i32> = cats.iter().map(|c| count(&|p| p.section != S::Archive && p.meta.as_ref().is_some_and(|m| m.categories.contains(&c.id)))).collect();
    let counts = ViewCounts {
        projects: count(&|p| p.section == S::Projects),
        reference: count(&|p| p.section == S::Reference),
        archive: count(&|p| p.section == S::Archive),
        all: count(&|p| p.section != S::Archive),
        unmanaged: count(&|p| !p.managed),
        categories: stable(&mut st.cache.counts_cats, per_cat),
    };
    // Where the gliding indicators show (motion-polish): the view's sidebar item exists, the
    // selected key is a row of the list.
    let view_listed = match view.kind {
        ViewKind::Category => cats.iter().any(|c| c.id == view.category.as_str()),
        ViewKind::Unmanaged => counts.unmanaged > 0,
        _ => true,
    };
    api.set_view_listed(view_listed);
    let selected_key = api.get_selected();
    api.set_selected_listed(!selected_key.is_empty() && st.row_keys.iter().any(|k| k.0 == selected_key.as_str()));
    if api.get_counts() != counts {
        api.set_counts(counts);
    }

    // ---- the right panel ----
    let selected = api.get_selected().to_string();
    let selected_project = projects.iter().find(|p| p.path == selected);
    let selected_sub = if selected.is_empty() || selected_project.is_some() {
        None
    } else {
        projects.iter().find_map(|p| st.subs.get(&p.path).and_then(|s| s.as_ref()).and_then(|l| l.iter().find(|s| s.core.abs_path == selected).map(|s| (p.clone(), s.clone()))))
    };
    if let Some(p) = selected_project {
        let row = project_row(st, p, cats);
        let meta = p.meta.as_ref();
        let own: Vec<&String> = meta.map(|m| m.categories.iter().collect()).unwrap_or_default();
        let cat_toggles: Vec<CatToggle> = cats
            .iter()
            .map(|c| CatToggle { id: c.id.clone().into(), name: c.name.clone().into(), color: convert::hex_color(&c.color), on: own.contains(&&c.id) })
            .collect();
        let subs = st.subs.get(&p.path);
        let (subs_state, items, any_detached) = match subs {
            None => (StatusState::Loading, Vec::new(), false),
            Some(None) => (StatusState::Failed, Vec::new(), false),
            Some(Some(list)) => (
                StatusState::Ok,
                list.iter()
                    .map(|s| SubItem {
                        key: s.core.abs_path.clone().into(),
                        path: s.core.path.clone().into(),
                        summary: sub_summary(&s.core).into(),
                        dirty: s.core.initialized && s.core.status.as_ref().is_some_and(|st| convert::uncommitted(st) > 0 || st.unpushed > 0),
                    })
                    .collect(),
                list.iter().any(|s| s.core.initialized && s.core.status.as_ref().is_some_and(|st| st.detached)),
            ),
        };
        let core_subs = subs.and_then(|s| s.as_ref()).map(|v| v.iter().map(|s| s.core.clone()).collect::<Vec<_>>());
        let view = DetailView {
            short_path: convert::short_path(&p.path, 36).into(),
            added: meta.map(|m| fmt_date(&m.created_at)).unwrap_or_default().into(),
            archived: meta.and_then(|m| m.archived_at.as_ref()).map(fmt_date).unwrap_or_default().into(),
            id8: meta.map(|m| m.id.chars().take(8).collect::<String>()).unwrap_or_default().into(),
            sub_name: Default::default(),
            sub_web_url: Default::default(),
            cats: stable(&mut st.cache.detail_cats, cat_toggles),
            subs_state,
            subs: stable(&mut st.cache.detail_subs, items),
            any_detached,
            has_sub_issues: has_sub_issues(&sub_issues(core_subs.as_ref())),
        };
        set_detail(&api, DetailKind::Project, row, view);
    } else if let Some((parent, sm)) = selected_sub {
        let row = sub_row(st, &parent, &sm);
        let view = DetailView {
            short_path: convert::short_path(&sm.core.abs_path, 36).into(),
            sub_name: sm.core.path.rsplit('/').next().unwrap_or(&sm.core.path).to_string().into(),
            sub_web_url: sm.core.remote.as_ref().map(repo_web_url).unwrap_or_default().into(),
            cats: stable(&mut st.cache.detail_cats, Vec::new()),
            subs: stable(&mut st.cache.detail_subs, Vec::new()),
            ..Default::default()
        };
        set_detail(&api, DetailKind::Sub, row, view);
    } else {
        api.set_detail(DetailKind::Summary);
    }

    // ---- Summary (summary.rs) ----
    super::summary::refresh(st, &projects, &api);
    api.set_ws_short_path(convert::short_path(&wsv.root, 36).into());
}

fn set_detail(api: &WorkspaceApi, kind: DetailKind, row: ListRow, view: DetailView) {
    if api.get_detail_row() != row {
        api.set_detail_row(row);
    }
    if api.get_detail_view() != view {
        api.set_detail_view(view);
    }
    api.set_detail(kind);
}

/// Submodule rows open and close (motion-polish; React snapped them in and out). A sub row whose
/// parent was already listed is new because it was expanded (or its submodules just loaded):
/// it's marked `enter`. One that went while its parent stays (collapsed) is kept, `leaving`,
/// after its parent's rows for `ms` (Theme.reflow), then dropped; returns when to look again.
/// Rows that come and go with their parent (a view switch, search) just appear. With reduce
/// motion (`ms` 0) nothing is marked.
fn reflow(st: &mut State, model: &slint::VecModel<ListRow>, mut rows: Vec<ListRow>, ms: i64) -> (Vec<ListRow>, Option<std::time::Duration>) {
    use std::collections::HashSet;
    use std::time::{Duration, Instant};
    if ms <= 0 {
        st.leaving.clear();
        return (rows, None);
    }
    let now = Instant::now();
    let old: Vec<ListRow> = model.iter().collect();
    let listed: HashSet<String> = old.iter().filter(|r| !r.leaving).map(|r| r.key.to_string()).collect();
    for r in rows.iter_mut() {
        if r.kind == RowKind::Sub && !listed.contains(r.key.as_str()) && listed.contains(r.project.path.as_str()) {
            r.enter = true;
        }
    }
    let keys: HashSet<String> = rows.iter().map(|r| r.key.to_string()).collect();
    let mut keep: Vec<ListRow> = Vec::new();
    for r in &old {
        if r.kind != RowKind::Sub || keys.contains(r.key.as_str()) || !keys.contains(r.project.path.as_str()) {
            continue;
        }
        // (a frame past the animation, so its last frame is drawn, as src/shell/layers.rs)
        let until = *st.leaving.entry(r.key.to_string()).or_insert(now + Duration::from_millis(ms as u64 + 20));
        if until > now {
            keep.push(ListRow { leaving: true, enter: false, ..r.clone() });
        }
    }
    st.leaving.retain(|k, _| keep.iter().any(|r| r.key.as_str() == k));
    for r in keep {
        let parent = r.project.path.clone();
        let Some(pi) = rows.iter().position(|x| x.kind == RowKind::Project && x.key == parent) else { continue };
        let mut at = pi + 1;
        while at < rows.len() && rows[at].kind == RowKind::Sub && rows[at].project.path == parent {
            at += 1;
        }
        rows.insert(at, r);
    }
    let next = st.leaving.values().min().map(|t| t.saturating_duration_since(now));
    (rows, next)
}

/// Write `rows` into the list model: row by row when the keys are the same (only rows that
/// changed), else the whole list.
fn update_model(model: &slint::VecModel<ListRow>, rows: Vec<ListRow>) {
    let same = model.row_count() == rows.len() && rows.iter().enumerate().all(|(i, r)| model.row_data(i).is_some_and(|m| m.key == r.key && m.kind == r.kind));
    if same {
        for (i, r) in rows.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&r) {
                model.set_row_data(i, r);
            }
        }
    } else {
        model.set_vec(rows);
    }
}

/// The key of the row before / after `key` in the list, for the arrow keys.
pub fn key_at(keys: &[(String, bool, String, bool)], selected: &str, delta: i32) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let i = keys.iter().position(|k| k.0 == selected).map(|i| i as i32).unwrap_or(-1);
    let j = if delta > 0 { (i + 1).min(keys.len() as i32 - 1) } else { (i - 1).max(0) };
    keys.get(j as usize).map(|k| k.0.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_core::meta::{ProjectMeta, Section as S, Source, SourceKind};

    fn project(folder: &str, section: S) -> Project {
        Project {
            folder: folder.into(),
            path: format!("C:/ws/{}/{folder}", section.dir_name()),
            section,
            managed: true,
            is_git: true,
            meta: Some(ProjectMeta::new(section, Source::new(SourceKind::New, None, None), Vec::new())),
            modified: None,
        }
    }

    fn with_category(mut p: Project, id: &str) -> Project {
        p.meta.as_mut().unwrap().categories.push(id.into());
        p
    }

    fn view(kind: ViewKind) -> ViewRef {
        ViewRef { kind, ..Default::default() }
    }

    fn category(id: &str, name: &str) -> core::workspace::Category {
        core::workspace::Category { id: id.into(), name: name.into(), color: "#888888".into(), unknown: Default::default() }
    }

    fn status() -> GitStatus {
        GitStatus {
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),
            remotes: vec![core::git::RemoteEntry { name: "origin".into(), url: "https://example.invalid/r.git".into() }],
            ..Default::default()
        }
    }

    fn submodule(path: &str, status: Option<GitStatus>) -> SubmoduleInfo {
        SubmoduleInfo {
            name: path.into(),
            path: path.into(),
            abs_path: format!("C:/ws/Projects/r/{path}"),
            url: None,
            remote: None,
            initialized: true,
            recorded: Some("abc1234".into()),
            checked_out: Some("abc1234".into()),
            moved: false,
            status,
        }
    }

    fn folders(list: &[Project]) -> Vec<&str> {
        list.iter().map(|p| p.folder.as_str()).collect()
    }

    #[test]
    fn each_view_holds_its_projects() {
        let active = project("a", S::Projects);
        let reference = project("r", S::Reference);
        let archived = with_category(project("old", S::Archive), "c1");
        let tagged = with_category(project("t", S::Reference), "c1");
        let loose = Project { managed: false, meta: None, ..project("loose", S::Projects) };
        let all = [&active, &reference, &archived, &tagged, &loose];
        let held = |v: &ViewRef| all.iter().filter(|p| in_view(p, v)).map(|p| p.folder.as_str()).collect::<Vec<_>>();

        assert_eq!(held(&view(ViewKind::All)), ["a", "r", "t", "loose"], "everything but the archive");
        assert_eq!(held(&ViewRef { section: Section::Reference, ..view(ViewKind::Section) }), ["r", "t"]);
        assert_eq!(held(&ViewRef { section: Section::Archive, ..view(ViewKind::Section) }), ["old"]);
        assert_eq!(held(&ViewRef { category: "c1".into(), ..view(ViewKind::Category) }), ["t"], "an archived project leaves its categories' views");
        assert_eq!(held(&ViewRef { category: "c2".into(), ..view(ViewKind::Category) }), [""; 0]);
        assert_eq!(held(&view(ViewKind::Unmanaged)), ["loose"]);
    }

    #[test]
    fn views_are_named_and_explained() {
        let cats = [category("c1", "Bots")];
        assert_eq!(view_label(&view(ViewKind::All), &cats), "All active");
        assert_eq!(view_label(&ViewRef { section: Section::Archive, ..view(ViewKind::Section) }, &cats), "Archive");
        assert_eq!(view_label(&ViewRef { category: "c1".into(), ..view(ViewKind::Category) }, &cats), "Bots");
        assert_eq!(view_label(&ViewRef { category: "gone".into(), ..view(ViewKind::Category) }, &cats), "Category");

        // A section's tooltip is its folder, with the workspace's own kind of slash.
        let archive = ViewRef { section: Section::Archive, ..view(ViewKind::Section) };
        assert_eq!(view_title(&archive, "D:\\Workspaces\\"), "D:\\Workspaces\\.archive");
        assert_eq!(view_title(&archive, "/home/me/ws"), "/home/me/ws/.archive");
        assert_eq!(view_title(&view(ViewKind::All), "D:\\Ws"), "Projects and Reference in D:\\Ws");
    }

    #[test]
    fn the_search_looks_at_names_remotes_categories_and_submodules() {
        let mut named = project("o__alpha", S::Projects);
        let meta = named.meta.as_mut().unwrap();
        meta.name = Some("Discord Bot".into());
        meta.source.remote = Some((&core::naming::parse_repo_input("octo/alpha").unwrap()).into());
        let tagged = with_category(project("beta", S::Projects), "c1");
        let parent = project("gamma", S::Reference);
        let archived = project("alpha-old", S::Archive);
        let projects = [named, tagged, parent.clone(), archived];
        let cats = [category("c1", "Websites")];
        let mut st = State::default();
        let sub = super::super::Sub { core: submodule("libs/engine", None), ui: Default::default() };
        st.subs.insert(parent.path.clone(), Some(vec![sub]));

        let found = |q: &str| shown(&st, &projects, &view(ViewKind::All), q, Sort::Name, &cats);
        assert_eq!(folders(&found("")), ["beta", "o__alpha", "gamma"], "by title: beta, Discord Bot, gamma");
        assert_eq!(folders(&found("discord")), ["o__alpha"], "the display name");
        assert_eq!(folders(&found("o__al")), ["o__alpha"], "the folder");
        assert_eq!(folders(&found("octo/alpha")), ["o__alpha"], "owner/repo");
        assert_eq!(folders(&found("websites")), ["beta"], "a category's name");
        assert_eq!(folders(&found("engine")), ["gamma"], "a submodule's path");
        assert_eq!(folders(&found("alpha-old")), [""; 0], "the archive isn't in this view");
        assert_eq!(folders(&found("nothing has this")), [""; 0]);
    }

    #[test]
    fn lists_sort_by_name_or_by_latest_activity() {
        let at = |day: u32| chrono::DateTime::parse_from_rfc3339(&format!("2026-11-{day:02}T12:00:00Z")).unwrap().with_timezone(&chrono::Utc);
        let committed = project("banana", S::Projects);
        let touched = Project { modified: Some(at(20)), ..project("Apple", S::Projects) };
        let quiet = project("cherry", S::Projects);
        let both = Project { modified: Some(at(1)), ..project("date", S::Projects) };
        let projects = [committed.clone(), touched, quiet, both.clone()];
        let mut st = State::default();
        let last_commit = |day| Some(core::git::CommitInfo { id: "abc1234".into(), summary: "x".into(), author: "a".into(), time: Some(at(day)) });
        let slot = |day| super::super::Slot { core: Some(GitStatus { last_commit: last_commit(day), ..status() }), ui: Default::default(), error: String::new() };
        st.statuses.insert(committed.path.clone(), slot(10));
        st.statuses.insert(both.path.clone(), slot(25));

        let sorted = |sort| shown(&st, &projects, &view(ViewKind::All), "", sort, &[]);
        assert_eq!(folders(&sorted(Sort::Name)), ["Apple", "banana", "cherry", "date"], "capitals don't come first");
        assert_eq!(
            folders(&sorted(Sort::Activity)),
            ["date", "Apple", "banana", "cherry"],
            "newest first: the last commit when there is one (even if the folder is older), else the folder's time, and nothing known last"
        );
    }

    #[test]
    fn pull_says_why_it_cant() {
        assert_eq!(pull_blocker(None).as_deref(), Some("Reading repo…"));
        assert_eq!(pull_blocker(Some(&status())), None);
        let no_remote = GitStatus { remotes: Vec::new(), ..status() };
        assert_eq!(pull_blocker(Some(&no_remote)).as_deref(), Some("This repo has no remote."));
        let unborn = GitStatus { unborn: true, ..status() };
        assert_eq!(pull_blocker(Some(&unborn)).as_deref(), Some("This repo has no commits yet."));
        let detached = GitStatus { branch: None, detached: true, upstream: None, ..status() };
        assert_eq!(pull_blocker(Some(&detached)).as_deref(), Some("Detached HEAD: put it on a branch first."));
        let local_branch = GitStatus { branch: Some("feat/x".into()), upstream: None, ..status() };
        assert_eq!(pull_blocker(Some(&local_branch)).as_deref(), Some("feat/x has no upstream branch."));
    }

    #[test]
    fn a_row_shows_where_head_is() {
        assert_eq!(head_label(None, None), "");
        assert_eq!(head_label(Some(&status()), Some("abc1234")), " · main");
        let detached = GitStatus { branch: None, detached: true, ..status() };
        assert_eq!(head_label(Some(&detached), Some("abc1234")), " · @ abc1234");
        assert_eq!(head_label(Some(&detached), None), " · detached");
        let unborn = GitStatus { branch: None, unborn: true, ..status() };
        assert_eq!(head_label(Some(&unborn), None), "");
    }

    #[test]
    fn submodule_work_is_counted_and_worded() {
        assert!(sub_issues(None).is_none());
        assert!(sub_issues(Some(&Vec::new())).is_none());

        let clean = submodule("clean", Some(status()));
        let missing = SubmoduleInfo { initialized: false, moved: true, ..submodule("missing", None) };
        let moved = SubmoduleInfo { moved: true, ..submodule("moved", Some(status())) };
        let busy = SubmoduleInfo { moved: true, ..submodule("busy", Some(GitStatus { modified: 1, untracked: 1, unpushed: 3, ..status() })) };
        let detached = submodule("detached", Some(GitStatus { branch: None, detached: true, ..status() }));
        let unreadable = submodule("unreadable", None);

        let all = vec![clean.clone(), missing.clone(), moved.clone(), busy.clone()];
        let issues = sub_issues(Some(&all));
        let i = issues.clone().unwrap();
        assert_eq!((i.total, i.missing, i.moved, i.changed, i.unpushed), (4, 1, 2, 1, 1), "one that isn't checked out counts only as missing");
        assert!(has_sub_issues(&issues));
        assert_eq!(subs_pill(&issues), ("Submodules: 1 changed · 1 unpushed · 2 moved · 1 not checked out".to_string(), true));

        let only_clean = sub_issues(Some(&vec![clean.clone()]));
        assert!(!has_sub_issues(&only_clean));
        assert_eq!(subs_pill(&only_clean), (String::new(), false));
        let only_moved = sub_issues(Some(&vec![moved.clone()]));
        assert_eq!(subs_pill(&only_moved), ("Submodules: 1 moved".to_string(), false), "moved alone isn't work that could be lost");

        assert_eq!(sub_summary(&clean), "main");
        assert_eq!(sub_summary(&missing), "not checked out");
        assert_eq!(sub_summary(&unreadable), "can't read");
        assert_eq!(sub_summary(&busy), "main · 2 changed · 3 unpushed · moved");
        assert_eq!(sub_summary(&detached), "detached @ abc1234");
    }

    #[test]
    fn the_arrow_keys_stop_at_the_ends() {
        let keys: Vec<(String, bool, String, bool)> = ["a", "b", "c"].iter().map(|k| (k.to_string(), false, k.to_string(), false)).collect();
        assert_eq!(key_at(&keys, "a", 1).as_deref(), Some("b"));
        assert_eq!(key_at(&keys, "b", -1).as_deref(), Some("a"));
        assert_eq!(key_at(&keys, "c", 1).as_deref(), Some("c"), "down on the last row stays");
        assert_eq!(key_at(&keys, "a", -1).as_deref(), Some("a"), "up on the first row stays");
        assert_eq!(key_at(&keys, "", 1).as_deref(), Some("a"), "nothing selected: down takes the first");
        assert_eq!(key_at(&keys, "gone", -1).as_deref(), Some("a"));
        assert_eq!(key_at(&[], "a", 1), None);
    }
}

