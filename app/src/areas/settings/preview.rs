//! Debug builds only: `HANGAR_SETTINGS=<tab>[,account|pat|error|loading|signed-out][,device][,update][,job]` opens
//! Settings on `<tab>` once a workspace is showing, with made-up GitHub states (a signed-in
//! account, a device code on screen, an update waiting, a failed account check). For the
//! side-by-side screenshots against the React dialog, whose harness uses the same values;
//! nothing is sent anywhere and nothing is stored.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use hangar_core::github::{Account, DeviceCode, TokenInfo};
use slint::ComponentHandle;

use super::State;
use crate::shell::Ctx;
use crate::ui::{App, SettingsApi};

pub(super) fn install(ctx: &Rc<Ctx>, _state: &Rc<State>) {
    let Ok(spec) = std::env::var("HANGAR_SETTINGS") else { return };
    let parts: Vec<String> = spec.split(',').map(|s| s.trim().to_string()).collect();
    let done = Rc::new(Cell::new(false));
    ctx.on_workspace_change(move |ctx| {
        if done.get() || ctx.workspace().is_none() {
            return;
        }
        done.set(true);
        let c = Rc::downgrade(ctx);
        let parts = parts.clone();
        // after the shell's own account check has answered
        slint::Timer::single_shot(Duration::from_millis(1500), move || {
            let Some(ctx) = c.upgrade() else { return };
            let Some(app) = ctx.app() else { return };
            let has = |p: &str| parts.iter().any(|x| x == p);
            if has("account") || has("pat") {
                ctx.set_account(Some(Some(account(has("pat")))), None);
            } else if has("error") {
                ctx.set_account(Some(None), Some("GitHub didn't accept the saved token (401 Bad credentials). Sign in again.".into()));
            } else if has("loading") {
                ctx.set_account(None, None);
            } else if has("signed-out") {
                ctx.set_account(Some(None), None);
            }
            if has("job") {
                // a running job (jobs.ts), so "Remove from Hangar" has to refuse
                std::mem::forget(ctx.jobs.start("Cloning octo-hangar/demo", None));
            }
            if has("update") {
                let g = app.global::<App>();
                let mut u = g.get_update();
                u.installed = true;
                u.has_available = true;
                u.available.version = "0.9.0".into();
                g.set_update(u);
            }
            app.global::<App>().invoke_open_settings(parts.first().cloned().unwrap_or_default().into());
            if has("device") {
                let d = DeviceCode {
                    device_code: "preview".into(),
                    user_code: "WDJB-MJHT".into(),
                    verification_uri: "https://github.com/login/device".into(),
                    expires_in: 900,
                    interval: 5,
                };
                // after GitHubTab's mount reset
                let w = app.as_weak();
                slint::Timer::single_shot(Duration::from_millis(100), move || {
                    if let Some(app) = w.upgrade() {
                        super::github::show_device(&app, &d);
                        app.global::<SettingsApi>().set_client_id_input("Ov23liPreviewClient01".into());
                    }
                });
            }
        });
    });
}

fn account(pat: bool) -> Account {
    let in_8h = chrono::Utc::now() + chrono::Duration::hours(8) + chrono::Duration::minutes(1);
    let renew_until = chrono::DateTime::parse_from_rfc3339("2027-05-26T12:00:00Z").unwrap().with_timezone(&chrono::Utc);
    Account {
        login: "octo-hangar".into(),
        name: Some("Octo Hangar".into()),
        avatar_url: None,
        orgs: vec!["Yoinky-Prj".into(), "hangar-labs".into(), "rust-tools".into()],
        scopes: Some(if pat { "repo, read:org" } else { "" }.into()).filter(|s: &String| !s.is_empty()),
        token: if pat {
            TokenInfo { kind: "pat", expires_at: None, renews: false, renew_until: None, pat_expires: Some("2027-02-01".into()) }
        } else {
            TokenInfo { kind: "device", expires_at: Some(in_8h), renews: true, renew_until: Some(renew_until), pat_expires: None }
        },
    }
}
