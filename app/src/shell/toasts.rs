//! The toast stack (common.tsx ToastProvider): at most 5 (the newest four plus the new one),
//! ok / info dismissed after 4.5 s, errors after 10 s, or by their ×.

use std::cell::Cell;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::ui::{App, AppWindow, ToastData, ToastKind};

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

/// Push a toast on `app` (any area can also call `App.toast(kind, text)` from .slint).
pub fn push(app: &AppWindow, kind: Kind, text: String) {
    push_slint(app, slint_kind(kind), text);
}

fn push_slint(app: &AppWindow, kind: ToastKind, text: String) {
    let g = app.global::<App>();
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    let mut items: Vec<ToastData> = g.get_toasts().iter().collect();
    let keep = items.len().saturating_sub(4);
    items.drain(..keep);
    items.push(ToastData { id, kind, text: text.into() });
    g.set_toasts(ModelRc::new(VecModel::from(items)));
    let weak = app.as_weak();
    let ms = if kind == ToastKind::Error { 10_000 } else { 4_500 };
    slint::Timer::single_shot(Duration::from_millis(ms), move || {
        if let Some(app) = weak.upgrade() {
            dismiss(&app, id);
        }
    });
}

pub fn dismiss(app: &AppWindow, id: i32) {
    let g = app.global::<App>();
    let items: Vec<ToastData> = g.get_toasts().iter().filter(|t| t.id != id).collect();
    g.set_toasts(ModelRc::new(VecModel::from(items)));
}

pub fn install(app: &AppWindow) {
    let g = app.global::<App>();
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
