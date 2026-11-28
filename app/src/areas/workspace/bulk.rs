//! WorkspaceScreen.tsx runAll(kind): fetch or pull every active repo with a remote and their
//! checked-out submodules, 4 at a time; archived projects are skipped. Pull is the same
//! fast-forward-only pull as the per-repo button. One summary toast at the end.

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

use super::{Bulk, STATUS_WORKERS, Ws, load_one, view};
use crate::jobs::JobGuard;
use crate::shell::ToastKind;

#[derive(Clone)]
struct Target {
    path: String,
    owner: String,
    label: String,
    is_sub: bool,
}

#[derive(Default)]
struct Run {
    kind: &'static str,
    queue: VecDeque<Target>,
    /// The repos whose statuses reload at the end (a parent for its submodules), in order.
    owners: VecDeque<String>,
    /// Reloads not finished yet.
    reloading: usize,
    active: usize,
    skipped: usize,
    ok: usize,
    changed: Vec<String>,
    failed: Vec<String>,
    moved: Vec<String>,
    subs_advanced: usize,
    job: Option<JobGuard>,
}

/// One target's result: ok, then (fetch) how far behind / (pull) commits and moved submodules.
enum Outcome {
    Fetched(Option<u32>),
    Pulled(usize, Vec<String>),
    Failed(String),
}

pub fn run_all(ws: &Rc<Ws>, kind: &'static str) {
    let Some(ctx) = ws.ctx() else { return };
    if ws.st.borrow().bulk.is_some() {
        return;
    }
    let mut targets = Vec::new();
    let mut skipped = 0;
    {
        let st = ws.st.borrow();
        let mut consider = |path: &str, owner: &str, label: String, is_sub: bool, s: Option<Option<&hangar_core::git::GitStatus>>| {
            // s: None = still loading (undefined), Some(None) = couldn't be read (null)
            if let Some(Some(s)) = s {
                if s.remotes.is_empty() {
                    return;
                }
                if kind == "pull" && view::pull_blocker(Some(s)).is_some() {
                    skipped += 1;
                    return;
                }
            }
            targets.push(Target { path: path.into(), owner: owner.into(), label, is_sub });
        };
        for p in ctx.projects() {
            if p.section == hangar_core::meta::Section::Archive || !p.is_git {
                continue;
            }
            let title = view::title(&p);
            consider(&p.path, &p.path, title.clone(), false, st.statuses.get(&p.path).map(|s| s.core.as_ref()));
            for sm in st.subs.get(&p.path).and_then(|s| s.as_ref()).into_iter().flatten() {
                if sm.core.initialized && sm.core.status.is_some() {
                    consider(&sm.core.abs_path, &p.path, format!("{title} › {}", sm.core.path), true, Some(sm.core.status.as_ref()));
                }
            }
        }
    }
    if targets.is_empty() {
        ws.toast(
            ToastKind::Info,
            if kind == "fetch" { "No active repos with a remote to fetch." } else { "No active repos can be pulled (they need a branch with an upstream)." },
        );
        return;
    }

    {
        let mut st = ws.st.borrow_mut();
        st.bulk = Some(Bulk { kind, done: 0, total: targets.len() });
        for t in &targets {
            st.busy.insert(t.path.clone(), kind);
        }
    }
    ws.refresh_view();
    let job = ctx.jobs.start(if kind == "fetch" { "Fetching all repos" } else { "Pulling all repos" }, None);
    let mut owners = VecDeque::new();
    let mut seen = HashSet::new();
    for t in &targets {
        if seen.insert(t.owner.clone()) {
            owners.push_back(t.owner.clone());
        }
    }
    let run = Rc::new(RefCell::new(Run { kind, queue: targets.into(), owners, skipped, job: Some(job), ..Default::default() }));
    for _ in 0..STATUS_WORKERS {
        run.borrow_mut().active += 1;
        next(ws, &run);
    }
}

/// A worker: take the next target, or finish when none are left.
fn next(ws: &Rc<Ws>, run: &Rc<RefCell<Run>>) {
    let Some(ctx) = ws.ctx() else { return };
    let t = run.borrow_mut().queue.pop_front();
    let Some(t) = t else {
        let last = {
            let mut r = run.borrow_mut();
            r.active -= 1;
            r.active == 0
        };
        if last {
            finish(ws, run);
        }
        return;
    };
    let kind = run.borrow().kind;
    let w = ws.clone();
    let r = run.clone();
    let path = t.path.clone();
    ctx.bridge.run(
        move |h| async move {
            if kind == "fetch" {
                match h.git_fetch(&path).await {
                    Ok(_) => {
                        let h2 = h.clone();
                        let p2 = path.clone();
                        let s = tokio::task::spawn_blocking(move || h2.git_status(&p2).ok()).await.ok().flatten();
                        Outcome::Fetched(s.and_then(|s| s.behind))
                    }
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            } else {
                match h.git_pull(&path).await {
                    Ok(out) => Outcome::Pulled(out.commits, out.moved_submodules),
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
        },
        move |out| {
            {
                let mut run = r.borrow_mut();
                match out {
                    Outcome::Fetched(behind) => {
                        run.ok += 1;
                        if let Some(b) = behind.filter(|b| *b > 0) {
                            run.changed.push(format!("{} ({b})", t.label));
                        }
                    }
                    Outcome::Pulled(commits, moved) => {
                        run.ok += 1;
                        if commits > 0 {
                            run.changed.push(format!("{} (+{commits})", t.label));
                            if t.is_sub {
                                run.subs_advanced += 1;
                            }
                        }
                        for m in moved {
                            run.moved.push(format!("{} › {m}", t.label));
                        }
                    }
                    Outcome::Failed(m) => {
                        if !m.contains("no remote") {
                            run.failed.push(format!("{}: {m}", t.label));
                        }
                    }
                }
            }
            {
                let mut st = w.st.borrow_mut();
                st.busy.remove(&t.path);
                if let Some(b) = st.bulk.as_mut() {
                    b.done += 1;
                }
            }
            w.refresh_view();
            next(&w, &r);
        },
    );
}

/// How many statuses reload at once after a bulk run. Started all at once, each took a thread of
/// the blocking pool: 220 repos ran 233 threads and peaked at 128 MB, and the heap kept 30 MB of
/// it. The reads after a pull are I/O-bound (the files it checked out are hashed again), so few
/// workers are slow (4: Pull all's toast after 30 s, not 9); 32 kept the old speed.
const RELOAD_WORKERS: usize = 32;

/// All targets done: end the job, reload the owners' statuses (RELOAD_WORKERS at a time), then
/// the summary toast.
fn finish(ws: &Rc<Ws>, run: &Rc<RefCell<Run>>) {
    {
        let mut r = run.borrow_mut();
        r.job.take();
        r.reloading = r.owners.len();
    }
    ws.st.borrow_mut().bulk = None;
    ws.refresh_view();
    for _ in 0..RELOAD_WORKERS {
        reload(ws, run);
    }
}

/// A reload worker: the next owner's status; the summary toast after the last one.
fn reload(ws: &Rc<Ws>, run: &Rc<RefCell<Run>>) {
    let Some(owner) = run.borrow_mut().owners.pop_front() else { return };
    let w = ws.clone();
    let r = run.clone();
    load_one(
        ws,
        &owner,
        None,
        Some(Box::new(move || {
            let last = {
                let mut run = r.borrow_mut();
                run.reloading -= 1;
                run.reloading == 0
            };
            if last {
                toast(&w, &r.borrow());
            } else {
                reload(&w, &r);
            }
        })),
    );
}

fn list(xs: &[String]) -> String {
    if xs.len() > 5 { format!("{} and {} more", xs[..5].join(", "), xs.len() - 5) } else { xs.join(", ") }
}

fn s(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn toast(ws: &Ws, run: &Run) {
    let mut parts: Vec<String> = if run.kind == "fetch" {
        vec![
            format!("Fetched {} repo{}.", run.ok, s(run.ok)),
            if run.changed.is_empty() { "Everything is up to date.".into() } else { format!("New commits to pull: {}.", list(&run.changed)) },
        ]
    } else {
        vec![
            if run.changed.is_empty() {
                format!("All {} repo{} were already up to date.", run.ok, s(run.ok))
            } else {
                format!("Pulled new commits into {} repo{}: {}.", run.changed.len(), s(run.changed.len()), list(&run.changed))
            },
            if run.skipped > 0 { format!("Skipped {} (detached or no upstream).", run.skipped) } else { String::new() },
            if run.subs_advanced > 0 {
                format!("{} submodule{} moved past the commit their parent pins; commit the parent to record it.", run.subs_advanced, s(run.subs_advanced))
            } else {
                String::new()
            },
            if run.moved.is_empty() { String::new() } else { format!("Pulled parents now pin different submodule commits: {}.", list(&run.moved)) },
        ]
    };
    if !run.failed.is_empty() {
        parts.push(format!("{} couldn't {}: {}", run.failed.len(), run.kind, list(&run.failed)));
    }
    let text = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    ws.toast(if run.failed.is_empty() { ToastKind::Ok } else { ToastKind::Error }, text);
}
