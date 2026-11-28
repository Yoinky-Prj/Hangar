//! The Summary panel's data (ui/areas/workspace/summary.slint): the active repos by state and
//! how fresh their remotes are, what needs attention and why, the folders to adopt, and the
//! latest commits. Everything comes from the statuses and submodule lists the screen loads
//! anyway (plus GitStatus.last_fetch, two file stats per repo): no extra git work, no network.
//! Models are replaced only when their content changed, so rows keep their hover state.

use chrono::{DateTime, Utc};
use hangar_core as core;
use slint::{Model, ModelRc};

use super::State;
use super::view::{fmt_date, sub_issues, title};
use crate::convert;
use crate::ui::{ActivityRow, AttentionRow, AttnChip, HealthSeg, LooseRow, WorkspaceApi, WsHealth};

type Project = core::workspace::ProjectEntry;
type GitStatus = core::git::GitStatus;

/// Rows of "Needs attention" before "Show N more".
const ATTENTION_SHOWN: usize = 5;
/// Folders listed under "Not managed yet" (the rest behind "Show all").
const LOOSE_SHOWN: usize = 4;
/// Commits in "Recent activity".
const ACTIVITY_SHOWN: usize = 6;
/// A repo whose remote wasn't fetched for this long is stale.
const STALE_SECS: i64 = 24 * 3600;

/// The last models handed to WorkspaceApi, to compare against.
#[derive(Default)]
pub struct Cache {
    attention: Vec<AttentionRow>,
    activity: Vec<ActivityRow>,
    loose: Vec<LooseRow>,
    segments: (Vec<HealthSeg>, ModelRc<HealthSeg>),
}

/// A repo's state on the status bar: each repo counted once, by the first that applies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RepoState {
    Conflicts,
    Diverged,
    Changes,
    Unpushed,
    Behind,
    Detached,
    Local,
    Clean,
    Unreadable,
    Checking,
}

/// The bar's order (left to right) with each state's tone and legend label.
const BAR: [(RepoState, &str, &str); 10] = [
    (RepoState::Clean, "ok", "clean"),
    (RepoState::Changes, "warn", "with changes"),
    (RepoState::Unpushed, "accent", "unpushed"),
    (RepoState::Behind, "teal", "behind"),
    (RepoState::Diverged, "danger", "diverged"),
    (RepoState::Conflicts, "danger", "with conflicts"),
    (RepoState::Detached, "violet", "detached"),
    (RepoState::Local, "", "without a remote"),
    (RepoState::Unreadable, "muted", "unreadable"),
    (RepoState::Checking, "loading", "checking"),
];

fn diverged(s: &GitStatus) -> bool {
    s.ahead.unwrap_or(0) > 0 && s.behind.unwrap_or(0) > 0
}

/// Uncommitted or unpushed work in the repo's submodules.
fn sub_work(st: &State, p: &Project) -> Option<crate::ui::SubIssues> {
    let subs = st.subs.get(&p.path).and_then(|s| s.as_ref()).map(|v| v.iter().map(|s| s.core.clone()).collect::<Vec<_>>());
    sub_issues(subs.as_ref())
}

fn repo_state(s: &GitStatus, subs: &Option<crate::ui::SubIssues>) -> RepoState {
    let sub_dirty = subs.as_ref().is_some_and(|i| i.changed + i.unpushed > 0);
    if s.conflicted > 0 {
        RepoState::Conflicts
    } else if diverged(s) {
        RepoState::Diverged
    } else if convert::uncommitted(s) > 0 || sub_dirty {
        RepoState::Changes
    } else if s.remotes.is_empty() && !s.unborn {
        RepoState::Local
    } else if s.unpushed > 0 {
        RepoState::Unpushed
    } else if s.behind.unwrap_or(0) > 0 {
        RepoState::Behind
    } else if s.detached {
        RepoState::Detached
    } else {
        RepoState::Clean
    }
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Severity of a chip tone, worst first (the row's order and its icon's tone).
fn rank(tone: &str) -> u8 {
    match tone {
        "danger" => 0,
        "warn" => 1,
        "accent" => 2,
        "teal" => 3,
        "violet" => 4,
        _ => 5,
    }
}

/// A "Needs attention" row for `p`, or None when it has nothing to do. `s` None = unreadable.
fn attention_row(p: &Project, s: Option<&GitStatus>, subs: &Option<crate::ui::SubIssues>) -> Option<(u8, i64, AttentionRow)> {
    let mut chips: Vec<AttnChip> = Vec::new();
    let mut meta: Vec<String> = Vec::new();
    let mut chip = |text: String, tone: &str, detail: String| {
        meta.push(if detail.is_empty() { text.clone() } else { format!("{text} ({detail})") });
        chips.push(AttnChip { text: text.into(), tone: tone.into() });
    };
    let mut branch = String::new();
    let mut branch_tip = String::new();
    let mut weight = 0i64;
    match s {
        None => chip("can't read".into(), "danger", "the repo couldn't be opened".into()),
        Some(s) => {
            if s.conflicted > 0 {
                chip(plural(s.conflicted, "conflict", "conflicts"), "danger", String::new());
            }
            let (ahead, behind) = (s.ahead.unwrap_or(0), s.behind.unwrap_or(0));
            if diverged(s) {
                chip(format!("↑{ahead} ↓{behind} diverged"), "danger", format!("{ahead} to push and {behind} to pull: pull can't fast-forward"));
            }
            let n = convert::uncommitted(s);
            if n > 0 {
                let parts: Vec<String> = [(s.staged, "staged"), (s.modified, "modified"), (s.untracked, "untracked"), (s.conflicted, "conflicted")]
                    .iter()
                    .filter(|(c, _)| *c > 0)
                    .map(|(c, l)| format!("{c} {l}"))
                    .collect();
                chip(format!("{n} changed"), "warn", parts.join(", "));
                weight += n as i64;
            }
            if s.remotes.is_empty() {
                if s.unpushed > 0 {
                    chip(plural(s.unpushed, "commit, no remote", "commits, no remote"), "", "they're only on this computer".into());
                    weight += s.unpushed as i64;
                }
            } else if s.unpushed > 0 && !diverged(s) {
                let more = if s.unpushed_capped { "+" } else { "" };
                chip(format!("↑{}{more} unpushed", s.unpushed), "accent", String::new());
                weight += s.unpushed as i64;
            }
            if behind > 0 && !diverged(s) {
                chip(format!("↓{behind} behind"), "teal", s.upstream.clone().map(|u| format!("new commits on {u}")).unwrap_or_default());
                weight += behind as i64;
            }
            if s.detached {
                let at = s.last_commit.as_ref().map(|c| format!(" at {}", c.id)).unwrap_or_default();
                chip(format!("detached{at}"), "violet", "not on a branch".into());
            }
            if !s.detached && !s.unborn && !s.remotes.is_empty() && s.upstream.is_none() {
                chip("no upstream".into(), "", format!("{} isn't tracking a remote branch", s.branch.as_deref().unwrap_or("this branch")));
            }
            if s.unborn {
                chip("no commits yet".into(), "", String::new());
            }
            if let Some(i) = subs.as_ref().filter(|i| i.changed + i.unpushed + i.moved + i.missing > 0) {
                let tone = if i.changed + i.unpushed > 0 { "warn" } else { "" };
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
                let first = parts.first().cloned().unwrap_or_default();
                chip(format!("submodules: {first}"), tone, parts.join(", "));
            }
            if let (Some(b), Some(d), false) = (&s.branch, &s.default_branch, s.detached) {
                if b != d {
                    branch = b.clone();
                    branch_tip = format!("on {b}, not {d}");
                    meta.push(branch_tip.clone());
                }
            }
        }
    }
    if chips.is_empty() && branch.is_empty() {
        return None;
    }
    let tone = chips.iter().min_by_key(|c| rank(&c.tone)).map(|c| c.tone.to_string()).unwrap_or_default();
    let r = rank(&tone);
    let row = AttentionRow {
        key: p.path.clone().into(),
        title: title(p).into(),
        meta: meta.join(" · ").into(),
        tone: tone.into(),
        chips: convert::model(chips),
        branch: branch.into(),
        branch_tip: branch_tip.into(),
    };
    Some((r, weight, row))
}

/// AttentionRow with its chips compared by content (the struct holds a model).
fn same_rows(a: &[AttentionRow], b: &[AttentionRow]) -> bool {
    let chips = |r: &AttentionRow| r.chips.iter().map(|c| (c.text.to_string(), c.tone.to_string())).collect::<Vec<_>>();
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.key == y.key && x.title == y.title && x.meta == y.meta && x.tone == y.tone && x.branch == y.branch && x.branch_tip == y.branch_tip && chips(x) == chips(y)
        })
}

fn ago(t: DateTime<Utc>) -> String {
    convert::rel_time(&t.to_rfc3339())
}

pub fn refresh(st: &mut State, projects: &[Project], api: &WorkspaceApi) {
    use core::meta::Section as S;
    let active: Vec<&Project> = projects.iter().filter(|p| p.section != S::Archive).collect();
    let repos: Vec<&&Project> = active.iter().filter(|p| p.is_git).collect();
    let loading = repos.iter().any(|p| !st.statuses.contains_key(&p.path));

    // ---- each repo's state, its attention row, its fetch time and last commit ----
    let mut counts = [0u32; BAR.len()];
    let mut attention: Vec<(u8, i64, AttentionRow)> = Vec::new();
    let mut fetches: Vec<(String, Option<DateTime<Utc>>)> = Vec::new();
    let mut commits: Vec<(DateTime<Utc>, ActivityRow)> = Vec::new();
    let mut behind = 0;
    let mut read = 0;
    for p in &repos {
        let slot = st.statuses.get(&p.path);
        let subs = sub_work(st, p);
        let state = match slot.map(|s| s.core.as_ref()) {
            None => RepoState::Checking,
            Some(None) => RepoState::Unreadable,
            Some(Some(s)) => repo_state(s, &subs),
        };
        counts[BAR.iter().position(|b| b.0 == state).unwrap_or(0)] += 1;
        if let Some(core) = slot.map(|s| s.core.as_ref()) {
            read += 1;
            if let Some(a) = attention_row(p, core, &subs) {
                attention.push(a);
            }
        }
        let Some(Some(s)) = slot.map(|s| s.core.as_ref()) else { continue };
        // behind and able to fast-forward: what Pull all can do something about
        if s.behind.unwrap_or(0) > 0 && s.ahead.unwrap_or(0) == 0 && !s.detached {
            behind += 1;
        }
        if !s.remotes.is_empty() {
            fetches.push((title(p), s.last_fetch));
        }
        if let Some(c) = &s.last_commit
            && let Some(t) = c.time
        {
            commits.push((
                t,
                ActivityRow {
                    key: p.path.clone().into(),
                    title: title(p).into(),
                    summary: if c.summary.is_empty() { "(no message)".into() } else { c.summary.clone().into() },
                    author: c.author.clone().into(),
                    ago: ago(t).into(),
                    when: format!("{} · {}", fmt_date(&t), c.id).into(),
                    tone: if p.section == S::Reference { "reference" } else { "projects" }.into(),
                },
            ));
        }
    }

    // ---- the status card ----
    let total = repos.len().max(1) as f32;
    let mut at = 0u32;
    let mut segments = Vec::new();
    for (i, (_, tone, label)) in BAR.iter().enumerate() {
        let n = counts[i];
        if n == 0 {
            continue;
        }
        segments.push(HealthSeg { tone: (*tone).into(), label: (*label).into(), n: n as i32, from: at as f32 / total, to: (at + n) as f32 / total });
        at += n;
    }
    let now = Utc::now();
    let newest = fetches.iter().filter_map(|f| f.1).max();
    let mut stale: Vec<&(String, Option<DateTime<Utc>>)> = fetches.iter().filter(|f| f.1.is_none_or(|t| (now - t).num_seconds() > STALE_SECS)).collect();
    stale.sort_by_key(|f| f.1);
    let stale_tip = if stale.is_empty() {
        String::new()
    } else {
        let mut lines: Vec<String> = stale.iter().take(8).map(|(name, t)| format!("{name}: {}", t.map(ago).unwrap_or("never".into()))).collect();
        if stale.len() > 8 {
            lines.push(format!("and {} more", stale.len() - 8));
        }
        format!("Not fetched in the last day:\n{}", lines.join("\n"))
    };
    let health = WsHealth {
        active: active.len() as i32,
        repos: repos.len() as i32,
        read,
        clean: counts[0] as i32,
        folders: active.iter().filter(|p| !p.is_git).count() as i32,
        segments: {
            let slot = &mut st.cache.summary.segments;
            if slot.0 != segments || slot.1.row_count() != segments.len() {
                slot.1 = convert::model(segments.clone());
                slot.0 = segments;
            }
            slot.1.clone()
        },
        remotes: fetches.len() as i32,
        fetched: match newest {
            Some(t) => format!("Fetched {}", ago(t)),
            None => "Never fetched".into(),
        }
        .into(),
        stale: match stale.len() {
            0 => String::new(),
            n if n == fetches.len() && n > 1 => "None fetched for a day".into(),
            n => format!("{n} not fetched for a day"),
        }
        .into(),
        stale_tip: stale_tip.into(),
        behind,
    };
    if api.get_health() != health {
        api.set_health(health);
    }

    // ---- needs attention: worst first, then the most work ----
    attention.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then_with(|| a.2.title.to_lowercase().cmp(&b.2.title.to_lowercase())));
    let attention: Vec<AttentionRow> = attention.into_iter().map(|a| a.2).collect();
    if !same_rows(&st.cache.summary.attention, &attention) || api.get_attention().row_count() != attention.len() {
        api.set_attention(convert::model(attention.clone()));
        api.set_attention_top(convert::model(attention.iter().take(ATTENTION_SHOWN).cloned().collect()));
        st.cache.summary.attention = attention;
    }
    api.set_attention_loading(loading);

    // ---- recent activity: the newest commits ----
    commits.sort_by(|a, b| b.0.cmp(&a.0));
    let activity: Vec<ActivityRow> = commits.into_iter().take(ACTIVITY_SHOWN).map(|c| c.1).collect();
    if st.cache.summary.activity != activity || api.get_activity().row_count() != activity.len() {
        api.set_activity(convert::model(activity.clone()));
        st.cache.summary.activity = activity;
    }

    // ---- not managed yet ----
    let mut loose: Vec<&Project> = projects.iter().filter(|p| !p.managed).collect();
    loose.sort_by_cached_key(|p| title(p).to_lowercase());
    api.set_loose_count(loose.len() as i32);
    let section = |s: S| match s {
        S::Projects => "Projects",
        S::Reference => "Reference",
        S::Archive => "Archive",
    };
    let loose: Vec<LooseRow> = loose
        .iter()
        .take(LOOSE_SHOWN)
        .map(|p| LooseRow {
            path: p.path.clone().into(),
            folder: p.folder.clone().into(),
            sub: format!("{} · {}", section(p.section), if p.is_git { "git repo" } else { "folder" }).into(),
        })
        .collect();
    if st.cache.summary.loose != loose || api.get_loose().row_count() != loose.len() {
        api.set_loose(convert::model(loose.clone()));
        st.cache.summary.loose = loose;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> GitStatus {
        GitStatus {
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),
            ahead: Some(0),
            behind: Some(0),
            default_branch: Some("main".into()),
            remotes: vec![core::git::RemoteEntry { name: "origin".into(), url: "https://example.invalid/r.git".into() }],
            ..Default::default()
        }
    }

    fn project() -> Project {
        Project { folder: "r".into(), path: "C:/ws/Projects/r".into(), section: core::meta::Section::Projects, managed: true, is_git: true, meta: None, modified: None }
    }

    #[test]
    fn states_take_the_worst_first() {
        let none = None;
        assert_eq!(repo_state(&status(), &none), RepoState::Clean);
        let s = GitStatus { ahead: Some(1), behind: Some(2), modified: 3, ..status() };
        assert_eq!(repo_state(&s, &none), RepoState::Diverged, "diverged beats changes");
        let s = GitStatus { modified: 1, unpushed: 2, ahead: Some(2), ..status() };
        assert_eq!(repo_state(&s, &none), RepoState::Changes);
        let s = GitStatus { unpushed: 2, ahead: Some(2), ..status() };
        assert_eq!(repo_state(&s, &none), RepoState::Unpushed);
        let s = GitStatus { behind: Some(4), ..status() };
        assert_eq!(repo_state(&s, &none), RepoState::Behind);
        let s = GitStatus { branch: None, detached: true, upstream: None, ahead: None, behind: None, ..status() };
        assert_eq!(repo_state(&s, &none), RepoState::Detached);
        let s = GitStatus { remotes: vec![], upstream: None, unpushed: 5, ..status() };
        assert_eq!(repo_state(&s, &none), RepoState::Local, "no remote: local, not unpushed");
        let subs = Some(crate::ui::SubIssues { total: 1, changed: 1, ..Default::default() });
        assert_eq!(repo_state(&status(), &subs), RepoState::Changes, "submodule work counts");
    }

    #[test]
    fn attention_rows_say_why() {
        let none = None;
        assert!(attention_row(&project(), Some(&status()), &none).is_none(), "a clean repo on its default branch");

        let s = GitStatus { ahead: Some(1), behind: Some(2), staged: 1, untracked: 2, ..status() };
        let (rank, weight, row) = attention_row(&project(), Some(&s), &none).unwrap();
        let chips: Vec<String> = row.chips.iter().map(|c| c.text.to_string()).collect();
        assert_eq!(chips, ["↑1 ↓2 diverged", "3 changed"]);
        assert_eq!((rank, weight, row.tone.as_str()), (0, 3, "danger"));
        assert!(row.meta.contains("1 staged, 2 untracked"), "{}", row.meta);

        let s = GitStatus { branch: Some("feat/x".into()), upstream: Some("origin/feat/x".into()), ..status() };
        let (_, _, row) = attention_row(&project(), Some(&s), &none).unwrap();
        assert_eq!(row.chips.row_count(), 0);
        assert_eq!((row.branch.as_str(), row.branch_tip.as_str()), ("feat/x", "on feat/x, not main"));

        let s = GitStatus { branch: None, detached: true, upstream: None, ahead: None, behind: None, last_commit: Some(core::git::CommitInfo { id: "abc1234".into(), summary: "x".into(), author: "a".into(), time: None }), ..status() };
        let (_, _, row) = attention_row(&project(), Some(&s), &none).unwrap();
        assert_eq!(row.chips.row_data(0).unwrap().text.as_str(), "detached at abc1234");
        assert_eq!(row.branch.as_str(), "", "a detached HEAD has no branch to show");

        let (_, _, row) = attention_row(&project(), None, &none).unwrap();
        assert_eq!(row.tone.as_str(), "danger");
    }
}
