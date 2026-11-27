//! The toast stack (common.tsx ToastProvider): at most 5 (the newest four plus the new one),
//! ok / info dismissed after 4.5 s, errors after 10 s, or by their ×.
//!
//! A dismissed toast animates out (toast-in backwards, Theme.exit-toast) before it goes: a
//! deliberate change from React, where it unmounts at once. It's `leaving` meanwhile, takes no
//! input (`cut`, on every press, wheel and key) and doesn't count towards the five.

use std::cell::Cell;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::ui::{App, AppWindow, Theme, ToastData, ToastKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ok,
    Error,
    Info,
}

thread_local! {
    static NEXT: Cell<i32> = const { Cell::new(1) };
}

fn slint_kind(k: Kind) -> ToastKind {
    match k {
        Kind::Ok => ToastKind::Ok,
        Kind::Error => ToastKind::Error,
        Kind::Info => ToastKind::Info,
    }
}

/// App.toasts, the VecModel `install` gave it (rows keep their instances, so each animates).
fn with_rows(app: &AppWindow, f: impl FnOnce(&VecModel<ToastData>)) {
    let m = app.global::<App>().get_toasts();
    if let Some(v) = m.as_any().downcast_ref::<VecModel<ToastData>>() {
        f(v);
    }
}

fn index(v: &VecModel<ToastData>, f: impl Fn(&ToastData) -> bool) -> Option<usize> {
    (0..v.row_count()).find(|&i| v.row_data(i).is_some_and(|t| f(&t)))
}

/// Push a toast on `app` (any area can also call `App.toast(kind, text)` from .slint).
pub fn push(app: &AppWindow, kind: Kind, text: String) {
    push_slint(app, slint_kind(kind), text);
}

fn push_slint(app: &AppWindow, kind: ToastKind, text: String) {
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    let mut shown = Vec::new();
    with_rows(app, |v| shown = v.iter().filter(|t| !t.leaving).map(|t| t.id).collect());
    for old in shown.iter().take(shown.len().saturating_sub(4)) {
        dismiss(app, *old);
    }
    with_rows(app, |v| v.push(ToastData { id, kind, text: text.into(), leaving: false }));
    let weak = app.as_weak();
    let ms = if kind == ToastKind::Error { 10_000 } else { 4_500 };
    slint::Timer::single_shot(Duration::from_millis(ms), move || {
        if let Some(app) = weak.upgrade() {
            dismiss(&app, id);
        }
    });
}

/// The toast animates out, then goes. With reduce motion it's invisible at once and goes at the
/// next turn of the event loop (not sooner: its own × may be what called this).
pub fn dismiss(app: &AppWindow, id: i32) {
    let exit = app.global::<Theme>().get_exit_toast();
    let mut leaving = false;
    with_rows(app, |v| {
        let Some(i) = index(v, |t| t.id == id && !t.leaving) else { return };
        if let Some(mut t) = v.row_data(i) {
            t.leaving = true;
            v.set_row_data(i, t);
            leaving = true;
        }
    });
    if leaving {
        let weak = app.as_weak();
        let ms = if exit > 0 { exit as u64 + 20 } else { 0 };
        slint::Timer::single_shot(Duration::from_millis(ms), move || {
            if let Some(app) = weak.upgrade() {
                with_rows(&app, |v| {
                    if let Some(i) = index(v, |t| t.id == id) {
                        v.remove(i);
                    }
                });
            }
        });
    }
}

/// A press, wheel or key is coming: the leaving toasts go now (src/shell/layers.rs `cut_all`).
pub fn cut(app: &AppWindow) {
    with_rows(app, |v| {
        while let Some(i) = index(v, |t| t.leaving) {
            v.remove(i);
        }
    });
}

pub fn install(app: &AppWindow) {
    let g = app.global::<App>();
    g.set_toasts(ModelRc::new(VecModel::<ToastData>::default()));
    let weak = app.as_weak();
    g.on_toast(move |kind, text| {
        if let Some(app) = weak.upgrade() {
            push_slint(&app, kind, text.to_string());
        }
    });
    let weak = app.as_weak();
    g.on_dismiss_toast(move |id| {
        if let Some(app) = weak.upgrade() {
            dismiss(&app, id);
        }
    });
}
