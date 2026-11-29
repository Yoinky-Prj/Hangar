//! GitHubTab (SettingsDialog.tsx): device-code sign-in with polling, personal access token,
//! sign-out. The tab's state (busy, device, token, clientId) is SettingsApi's; it starts
//! afresh each time the tab mounts (`github-shown`), and leaving the tab or closing the
//! dialog stops the polling, as the component's cleanup does.

use std::rc::Rc;
use std::time::Duration;

use hangar_core::github::{DeviceCode, PollResult};
use slint::ComponentHandle;

use super::State;
use crate::convert;
use crate::shell::{Ctx, ToastKind};
use crate::ui::{AppWindow, SettingsApi};

pub(super) fn install(ctx: &Rc<Ctx>, app: &AppWindow, state: &Rc<State>) {
    let api = app.global::<SettingsApi>();

    // mount: useState(settings.githubClientId ?? ""), device null, token "", busy false
    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_github_shown(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        unmount(&app, &st);
        let api = app.global::<SettingsApi>();
        api.set_busy(false);
        api.set_token_input("".into());
        let own = ctx.settings().github_client_id.unwrap_or_default();
        api.set_own_app(!own.trim().is_empty());
        api.set_client_id_input(own.into());
    });

    // startDevice(): save the client id if it changed (empty: Hangar's own OAuth App), ask
    // GitHub for a code, start polling.
    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_start_device(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let api = app.global::<SettingsApi>();
        // With "Use my own OAuth App" closed, whatever is left in its field doesn't count.
        let client_id = if api.get_own_app() { api.get_client_id_input().to_string() } else { String::new() };
        api.set_busy(true);
        if ctx.settings().github_client_id.unwrap_or_default() != client_id.trim() {
            match ctx.hangar().set_github_client_id(&client_id) {
                Ok(s) => ctx.set_settings(s),
                Err(e) => {
                    ctx.toast_error(e);
                    api.set_busy(false);
                    return;
                }
            }
        }
        let mount = st.mount.get();
        let (c, st) = (Rc::downgrade(&ctx), st.clone());
        ctx.bridge.run(
            |h| async move { h.github_start_device().await },
            move |res| {
                let Some(ctx) = c.upgrade() else { return };
                let Some(app) = ctx.app() else { return };
                if st.mount.get() != mount {
                    return; // the tab unmounted meanwhile
                }
                let api = app.global::<SettingsApi>();
                api.set_busy(false);
                match res {
                    Ok(d) => {
                        show_device(&app, &d);
                        let interval = d.interval;
                        poll(&ctx, &st, d.device_code, interval);
                    }
                    Err(e) => ctx.toast_error(e),
                }
            },
        );
    });

    let st = state.clone();
    let weak = app.as_weak();
    api.on_cancel_device(move || {
        if let Some(app) = weak.upgrade() {
            stop_polling(&app, &st);
        }
    });

    let c = Rc::downgrade(ctx);
    api.on_open_verification(move || {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        let uri = app.global::<SettingsApi>().get_device().verification_uri.to_string();
        if let Err(e) = ctx.hangar().open_url(&uri) {
            ctx.toast_error(e);
        }
    });

    // navigator.clipboard.writeText(userCode): no message either way
    let weak = app.as_weak();
    api.on_copy_code(move || {
        if let Some(app) = weak.upgrade() {
            let code = app.global::<SettingsApi>().get_device().user_code.to_string();
            let _ = crate::platform::copy_text(&code);
        }
    });

    // saveToken()
    let (c, st) = (Rc::downgrade(ctx), state.clone());
    api.on_sign_in_token(move |token| {
        let Some(ctx) = c.upgrade() else { return };
        let Some(app) = ctx.app() else { return };
        app.global::<SettingsApi>().set_busy(true);
        let mount = st.mount.get();
        let token = token.to_string();
        let (c, st) = (Rc::downgrade(&ctx), st.clone());
        ctx.bridge.run(
            move |h| async move { h.github_sign_in_token(&token).await },
            move |res| {
                let Some(ctx) = c.upgrade() else { return };
                let Some(app) = ctx.app() else { return };
                let api = app.global::<SettingsApi>();
                let mounted = st.mount.get() == mount;
                match res {
                    Ok(a) => {
                        if mounted {
                            api.set_token_input("".into());
                        }
                        let login = a.login.clone();
                        ctx.replace_account(Some(a));
                        ctx.toast(ToastKind::Ok, format!("Signed in to GitHub as {login}."));
                    }
                    Err(e) => ctx.toast_error(e),
                }
                if mounted {
                    api.set_busy(false);
                }
            },
        );
    });

    // signOut()
    let c = Rc::downgrade(ctx);
    api.on_sign_out(move || {
        let Some(ctx) = c.upgrade() else { return };
        match ctx.hangar().github_sign_out() {
            Ok(()) => {
                ctx.replace_account(None);
                ctx.toast(ToastKind::Ok, "Signed out of GitHub. The token was removed from this computer.");
            }
            Err(e) => ctx.toast_error(e),
        }
    });
}

pub(super) fn show_device(app: &AppWindow, d: &DeviceCode) {
    let api = app.global::<SettingsApi>();
    api.set_device(convert::device_code(d));
    api.set_device_label(d.verification_uri.replacen("https://", "", 1).into());
    api.set_has_device(true);
}

/// The tab unmounted (left, dialog closed) or mounts again: drop what's in flight.
pub(super) fn unmount(app: &AppWindow, state: &State) {
    state.mount.set(state.mount.get() + 1);
    stop_polling(app, state);
}

/// stopPolling(): no more polls, back to the client-id form.
fn stop_polling(app: &AppWindow, state: &State) {
    state.poll_gen.set(state.poll_gen.get() + 1);
    state.poll_timer.borrow_mut().take();
    app.global::<SettingsApi>().set_has_device(false);
}

/// poll(d, interval): ask again after `interval` seconds until GitHub answers.
fn poll(ctx: &Rc<Ctx>, state: &Rc<State>, device_code: String, interval: u64) {
    let generation = state.poll_gen.get();
    let timer = slint::Timer::default();
    let (c, st) = (Rc::downgrade(ctx), state.clone());
    timer.start(slint::TimerMode::SingleShot, Duration::from_secs(interval.max(1)), move || {
        let Some(ctx) = c.upgrade() else { return };
        if st.poll_gen.get() != generation {
            return;
        }
        let code = device_code.clone();
        let device_code = device_code.clone();
        let (c, st) = (Rc::downgrade(&ctx), st.clone());
        ctx.bridge.run(
            move |h| async move { h.github_poll_device(&code).await },
            move |res| {
                let Some(ctx) = c.upgrade() else { return };
                let Some(app) = ctx.app() else { return };
                if st.poll_gen.get() != generation {
                    return; // cancelled meanwhile
                }
                match res {
                    Ok(PollResult::Pending) => poll(&ctx, &st, device_code, interval),
                    Ok(PollResult::SlowDown { interval }) => poll(&ctx, &st, device_code, interval),
                    Ok(PollResult::Done { account }) => {
                        stop_polling(&app, &st);
                        let login = account.login.clone();
                        ctx.replace_account(Some(account));
                        ctx.toast(ToastKind::Ok, format!("Signed in to GitHub as {login}."));
                    }
                    Ok(r) => {
                        stop_polling(&app, &st);
                        let expired = matches!(r, PollResult::Expired);
                        ctx.toast(ToastKind::Error, if expired { "The code expired. Start again." } else { "Sign-in was cancelled on GitHub." });
                    }
                    Err(e) => {
                        stop_polling(&app, &st);
                        ctx.toast_error(e);
                    }
                }
            },
        );
    });
    *state.poll_timer.borrow_mut() = Some(timer);
}
