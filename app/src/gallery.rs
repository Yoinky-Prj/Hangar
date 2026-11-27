//! `--gallery`: the widget kit in every state. One window per theme (light left, dark right),
//! or just one with `--gallery=light` / `--gallery=dark`. A window's theme switch follows
//! Windows ("System") or pins light / dark.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::ui::{GalleryWindow, Theme, ToastData, ToastKind};

fn open(choice: &str) -> Result<GalleryWindow, slint::PlatformError> {
    let w = GalleryWindow::new()?;
    w.set_theme_choice(choice.into());
    if let Some(y) = std::env::var("HANGAR_GALLERY_SCROLL").ok().and_then(|v| v.parse::<f32>().ok()) {
        let weak = w.as_weak();
        // After the first layout, so the content height is known.
        slint::Timer::single_shot(Duration::from_millis(300), move || {
            if let Some(w) = weak.upgrade() {
                w.set_scroll_y(y);
            }
        });
    }
    crate::shell::overlay::install(&w, || {}, || {});

    // Theme: follow Windows unless this window's switch pins it.
    let choice = Rc::new(RefCell::new(choice.to_string()));
    let apply = {
        let weak = w.as_weak();
        let choice = choice.clone();
        move |look: crate::theme::SystemLook| {
            let Some(w) = weak.upgrade() else { return };
            let t = w.global::<Theme>();
            t.set_dark(match choice.borrow().as_str() {
                "light" => false,
                "dark" => true,
                _ => look.dark,
            });
            t.set_reduce_motion(look.reduce_motion);
        }
    };
    let apply = Rc::new(apply);
    {
        let apply = apply.clone();
        crate::theme::follow(&w, move |look| apply(look));
    }
    {
        let apply = apply.clone();
        w.on_theme_chosen(move |c| {
            *choice.borrow_mut() = c.to_string();
            apply(crate::theme::read());
        });
    }

    // Toasts, as the app's toast host does it.
    let next = Rc::new(std::cell::Cell::new(1));
    let weak = w.as_weak();
    w.on_toast(move |kind, text| {
        let Some(w) = weak.upgrade() else { return };
        let id = next.get();
        next.set(id + 1);
        let mut items: Vec<ToastData> = w.get_toasts().iter().collect();
        let keep = items.len().saturating_sub(4);
        items.drain(..keep);
        items.push(ToastData { id, kind, text, leaving: false });
        w.set_toasts(ModelRc::new(VecModel::from(items)));
        let weak = w.as_weak();
        let ms = if kind == ToastKind::Error { 10_000 } else { 4_500 };
        slint::Timer::single_shot(Duration::from_millis(ms), move || {
            if let Some(w) = weak.upgrade() {
                let items: Vec<ToastData> = w.get_toasts().iter().filter(|t| t.id != id).collect();
                w.set_toasts(ModelRc::new(VecModel::from(items)));
            }
        });
    });
    let weak = w.as_weak();
    w.on_dismiss_toast(move |id| {
        if let Some(w) = weak.upgrade() {
            let items: Vec<ToastData> = w.get_toasts().iter().filter(|t| t.id != id).collect();
            w.set_toasts(ModelRc::new(VecModel::from(items)));
        }
    });
    Ok(w)
}

pub fn run(which: &str) -> Result<(), slint::PlatformError> {
    let choices: Vec<&str> = match which {
        "light" => vec!["light"],
        "dark" => vec!["dark"],
        "system" => vec!["system"],
        _ => vec!["light", "dark"],
    };
    let mut windows = Vec::new();
    for (i, c) in choices.iter().enumerate() {
        let w = open(c)?;
        if choices.len() > 1 {
            w.window().set_position(slint::LogicalPosition::new(20.0 + i as f32 * 1200.0, 20.0));
        }
        w.show()?;
        windows.push(w);
    }
    slint::run_event_loop()?;
    drop(windows);
    Ok(())
}
