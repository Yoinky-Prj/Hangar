//! Branches.tsx: BranchesApi, the branch list of the repo shown in the panel and its actions
//! (switch, check out a remote branch, create, fast-forward, delete). Each action runs with a
//! busy key and a job, reports in a toast, then reloads the owning project and the list.

use std::cell::RefCell;
use std::rc::Rc;

use hangar_core as core;
use slint::ComponentHandle;

use super::{Ws, load_one, view};
use crate::convert;
use crate::shell::{Ctx, ToastKind};
use crate::ui::{BranchRow, BranchesApi, RemoteRow, StatusState};

const SUB_NOTE: &str = " Submodules weren't changed; check whether this branch pins different commits.";

/// The branch-sub line of a local branch.
fn local_sub(b: &core::branches::LocalBranch) -> String {
    let mut s = match (&b.upstream, b.upstream_gone) {
        (Some(up), _) => {
            let (a, bh) = (b.ahead.unwrap_or(0), b.behind.unwrap_or(0));
            if a > 0 || bh > 0 { format!("{up} · ↑{a} ↓{bh}") } else { format!("{up} · up to date") }
        }
        (None, true) => "upstream was deleted on the remote".into(),
        (None, false) => "local only".into(),
    };
    if let Some(t) = b.last_commit.as_ref().and_then(|c| c.time) {
        s += &format!(" · {}", view::ago(&Some(t)));
    }
    s
}

fn remote_sub(rb: &core::branches::RemoteBranch) -> String {
    rb.last_commit.as_ref().map(|c| format!("{} · {}", c.summary, view::ago(&c.time))).unwrap_or_default()
}

/// What the section waits for: the latest path asked for.
#[derive(Default)]
struct Wanted {
    path: String,
}

fn load(ws: &Rc<Ws>, wanted: &Rc<RefCell<Wanted>>, path: &str) {
    let Some(ctx) = ws.ctx() else { return };
    wanted.borrow_mut().path = path.to_string();
    let p = path.to_string();
    let c = Rc::downgrade(&ctx);
    let wanted = wanted.clone();
    let path = path.to_string();
    ctx.bridge.blocking(
        move |h| h.git_branches(&p),
        move |res| {
            let Some(app) = c.upgrade().and_then(|c| c.app()) else { return };
            if wanted.borrow().path != path {
                return;
            }
            let api = app.global::<BranchesApi>();
            match res {
                Ok(list) => {
                    let ui = convert::branch_list(&list);
                    // the converted LocalBranch rows, with their sub lines
                    let rows: Vec<BranchRow> = list
                        .local
                        .iter()
                        .enumerate()
                        .map(|(i, b)| BranchRow { b: slint::Model::row_data(&ui.local, i).unwrap_or_default(), sub: local_sub(b).into() })
                        .collect();
                    let remote: Vec<RemoteRow> = list
                        .remote
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.local.is_none())
                        .map(|(i, r)| RemoteRow { rb: slint::Model::row_data(&ui.remote, i).unwrap_or_default(), sub: remote_sub(r).into() })
                        .collect();
                    api.set_local(convert::model(rows));
                    api.set_remote_only(convert::model(remote));
                    api.set_list(ui);
                    api.set_error("".into());
                    api.set_state(StatusState::Ok);
                }
                Err(e) => {
                    api.set_error(e.to_string().into());
                    api.set_state(StatusState::Failed);
                }
            }
            api.set_path(path.into());
        },
    );
}

/// run(key, fn): one branch action at a time.
fn run(
    ws: &Rc<Ws>,
    wanted: &Rc<RefCell<Wanted>>,
    path: &str,
    owner: &str,
    key: String,
    work: impl FnOnce(std::sync::Arc<core::Hangar>) -> Result<String, String> + Send + 'static,
    on_ok: impl FnOnce() + 'static,
) {
    let Some(ctx) = ws.ctx() else { return };
    let Some(app) = ctx.app() else { return };
    let api = app.global::<BranchesApi>();
    if !api.get_busy().is_empty() {
        return;
    }
    api.set_busy(key.into());
    let job = ctx.jobs.start(format!("Changing branches in {}", convert::base_name(path)), None);
    let w = ws.clone();
    let wanted = wanted.clone();
    let path = path.to_string();
    let owner = owner.to_string();
    let h = ctx.bridge.hangar.clone();
    ctx.bridge.background(
        move || work(h),
        move |res| {
            match res {
                Ok(text) => {
                    on_ok();
                    w.toast(ToastKind::Ok, text);
                }
                Err(e) => w.toast_error(e),
            }
            drop(job);
            if let Some(app) = w.ctx().and_then(|c| c.app()) {
                app.global::<BranchesApi>().set_busy("".into());
            }
            load_one(&w, &owner, None, None);
            load(&w, &wanted, &path);
        },
    );
}

pub fn install(ctx: &Rc<Ctx>, ws: &Rc<Ws>) {
    let Some(app) = ctx.app() else { return };
    let api = app.global::<BranchesApi>();
    let wanted = Rc::new(RefCell::new(Wanted::default()));

    let (w, wt) = (ws.clone(), wanted.clone());
    api.on_load(move |path| load(&w, &wt, &path));

    let (w, wt) = (ws.clone(), wanted.clone());
    api.on_switch_to(move |path, name, owner, sub_note| {
        let (p, n) = (path.to_string(), name.to_string());
        run(&w, &wt, &path, &owner, format!("switch:{name}"), move |h| {
            h.git_switch_branch(&p, &n).map_err(|e| e.to_string())?;
            Ok(format!("Switched to {n}.{}", if sub_note { SUB_NOTE } else { "" }))
        }, || {});
    });

    let (w, wt) = (ws.clone(), wanted.clone());
    api.on_checkout_remote(move |path, remote, owner, sub_note| {
        let (p, rb) = (path.to_string(), remote.to_string());
        run(&w, &wt, &path, &owner, format!("checkout:{remote}"), move |h| {
            let name = h.git_checkout_remote(&p, &rb).map_err(|e| e.to_string())?;
            Ok(format!("Checked out {rb} as {name}.{}", if sub_note { SUB_NOTE } else { "" }))
        }, || {});
    });

    let (w, wt) = (ws.clone(), wanted.clone());
    api.on_create(move |path, name, switch, owner| {
        let (p, n) = (path.to_string(), name.to_string());
        let weak = w.ctx.clone();
        run(&w, &wt, &path, &owner, "create".into(), move |h| {
            let name = h.git_create_branch(&p, &n, None, switch).map_err(|e| e.to_string())?;
            Ok(if switch { format!("Created {name} and switched to it.") } else { format!("Created {name}.") })
        }, move || {
            // setNewName(""); setCreating(false)
            if let Some(app) = weak.upgrade().and_then(|c| c.app()) {
                let api = app.global::<BranchesApi>();
                api.set_created(api.get_created() + 1);
            }
        });
    });

    let (w, wt) = (ws.clone(), wanted.clone());
    api.on_update(move |path, name, owner| {
        let (p, n) = (path.to_string(), name.to_string());
        let rt = w.ctx().map(|c| c.bridge.runtime().clone());
        run(&w, &wt, &path, &owner, format!("update:{name}"), move |h| {
            let rt = rt.ok_or_else(|| "The window is closing.".to_string())?;
            let out = rt.block_on(h.git_update_branch(&p, &n)).map_err(|e| e.to_string())?;
            Ok(if out.commits > 0 {
                format!("Fast-forwarded {n} by {} commit{}.", out.commits, if out.commits == 1 { "" } else { "s" })
            } else {
                format!("{n} is already up to date.")
            })
        }, || {});
    });

    let (w, wt) = (ws.clone(), wanted.clone());
    api.on_delete(move |path, name, owner| {
        let (p, n) = (path.to_string(), name.to_string());
        run(&w, &wt, &path, &owner, format!("delete:{name}"), move |h| {
            h.git_delete_branch(&p, &n).map_err(|e| e.to_string())?;
            Ok(format!("Deleted {n}."))
        }, || {});
    });
}
