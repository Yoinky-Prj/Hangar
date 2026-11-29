//! Window-level input the floating UI needs, watched before Slint handles it (like React's
//! document listeners) and always passed on:
//! - a press outside the open context menu / popover closes it, and the press still reaches
//!   what's under it (ContextMenu, WorkspaceSwitcher);
//! - window blur and resize close them too;
//! - any press, key or wheel hides the tooltip (Tooltips.tsx `dismiss`);
//! - keyboard vs pointer for :focus-visible (FocusState.keyboard);
//! - any press, key or wheel first ends the closing animations (`cut`: the layers and toasts
//!   still animating out go), so the input lands on what's under them (src/shell/layers.rs).
//!
//! When one of those closes a menu or popover, `refocus` runs right then, before Slint sees
//! the press: the closed layer may have held the focus (the switcher's search box), and in a
//! browser the focus falls back to the document. The press itself then focuses what it lands
//! on, if that takes focus. A closing menu that has the focus hands it to `refocus` as well
//! (Overlay.release-focus).

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::{EventResult, WinitWindowAccessor};

use crate::ui::{FocusState, Overlay, Rect, TipState};

fn inside(r: &Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

/// A press (at window coordinates), key or wheel, about to reach Slint.
#[derive(Clone, Copy, Debug)]
pub enum Input {
    Press(f32, f32),
    Key,
    Wheel,
}

fn hide_tip(tips: &TipState) {
    tips.set_shown(false);
    tips.set_dismissed(tips.get_dismissed() + 1);
}

fn close_menu(ov: &Overlay, refocus: &dyn Fn()) {
    if ov.get_menu_open() {
        ov.set_menu_open(false);
        ov.set_menu_outside(ov.get_menu_outside() + 1);
        refocus();
    }
}

fn close_popover(ov: &Overlay, refocus: &dyn Fn()) {
    if ov.get_popover_open() {
        ov.set_popover_open(false);
        ov.set_popover_outside(ov.get_popover_outside() + 1);
        refocus();
    }
}

/// What the window hook does before Slint handles `input` (src/drive.rs runs it too: its
/// events go straight to Slint).
pub fn before<T>(app: &T, input: Input, refocus: &dyn Fn(), cut: &dyn Fn())
where
    T: ComponentHandle + 'static,
    for<'a> TipState<'a>: slint::Global<'a, T>,
    for<'a> Overlay<'a>: slint::Global<'a, T>,
    for<'a> FocusState<'a>: slint::Global<'a, T>,
{
    // First: the layers still animating out go. A press may then close a menu or popover
    // (below), which animates out in turn.
    cut();
    match input {
        Input::Press(..) => app.global::<FocusState>().set_keyboard(false),
        Input::Key => app.global::<FocusState>().set_keyboard(true),
        Input::Wheel => {}
    }
    hide_tip(&app.global::<TipState>());
    if let Input::Press(x, y) = input {
        let ov = app.global::<Overlay>();
        // A press on the open menu belongs to the menu: a popover under it stays (the menu of
        // a text field inside the popover, whose pick then has a field to act on).
        let on_menu = ov.get_menu_open() && inside(&ov.get_menu_rect(), x, y);
        if ov.get_menu_open() && !on_menu {
            close_menu(&ov, refocus);
        }
        if !on_menu && ov.get_popover_open() && !inside(&ov.get_popover_rect(), x, y) && !inside(&ov.get_popover_anchor(), x, y) {
            close_popover(&ov, refocus);
        }
    }
}

/// Install on any window that uses the kit's overlays (the app and the gallery).
pub fn install<T>(app: &T, refocus: impl Fn() + 'static, cut: impl Fn() + 'static)
where
    T: ComponentHandle + 'static,
    for<'a> TipState<'a>: slint::Global<'a, T>,
    for<'a> Overlay<'a>: slint::Global<'a, T>,
    for<'a> FocusState<'a>: slint::Global<'a, T>,
{
    let refocus = Rc::new(refocus);
    let r = refocus.clone();
    app.global::<Overlay>().on_release_focus(move || r());
    let weak = app.as_weak();
    let cursor = Rc::new(Cell::new((f32::NAN, f32::NAN)));
    app.window().on_winit_window_event(move |window, event| {
        let Some(app) = weak.upgrade() else { return EventResult::Propagate };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let s = window.scale_factor();
                cursor.set((position.x as f32 / s, position.y as f32 / s));
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } => {
                let (x, y) = cursor.get();
                before(&app, Input::Press(x, y), &*refocus, &cut);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                before(&app, Input::Key, &*refocus, &cut);
            }
            WindowEvent::MouseWheel { .. } => before(&app, Input::Wheel, &*refocus, &cut),
            WindowEvent::Focused(false) => {
                hide_tip(&app.global::<TipState>());
                close_menu(&app.global::<Overlay>(), &*refocus);
                close_popover(&app.global::<Overlay>(), &*refocus);
            }
            WindowEvent::Resized(_) => {
                close_menu(&app.global::<Overlay>(), &*refocus);
                close_popover(&app.global::<Overlay>(), &*refocus);
            }
            WindowEvent::CursorLeft { .. } => {
                cursor.set((f32::NAN, f32::NAN));
            }
            _ => {}
        }
        EventResult::Propagate
    });
}
