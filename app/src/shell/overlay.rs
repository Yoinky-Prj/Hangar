//! Window-level input the floating UI needs, watched before Slint handles it (like React's
//! document listeners) and always passed on:
//! - a press outside the open context menu / popover closes it, and the press still reaches
//!   what's under it (ContextMenu, WorkspaceSwitcher);
//! - window blur and resize close them too;
//! - any press, key or wheel hides the tooltip (Tooltips.tsx `dismiss`);
//! - keyboard vs pointer for :focus-visible (FocusState.keyboard).

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::{EventResult, WinitWindowAccessor};

use crate::ui::{FocusState, Overlay, Rect, TipState};

fn inside(r: &Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

/// Install on any window that uses the kit's overlays (the app and the gallery).
pub fn install<T>(app: &T)
where
    T: ComponentHandle + 'static,
    for<'a> TipState<'a>: slint::Global<'a, T>,
    for<'a> Overlay<'a>: slint::Global<'a, T>,
    for<'a> FocusState<'a>: slint::Global<'a, T>,
{
    let weak = app.as_weak();
    let cursor = Rc::new(Cell::new((f32::NAN, f32::NAN)));
    app.window().on_winit_window_event(move |window, event| {
        let Some(app) = weak.upgrade() else { return EventResult::Propagate };
        let tips = app.global::<TipState>();
        let ov = app.global::<Overlay>();
        let hide_tip = || {
            tips.set_shown(false);
            tips.set_dismissed(tips.get_dismissed() + 1);
        };
        let close_menu = || {
            if ov.get_menu_open() {
                ov.set_menu_open(false);
                ov.set_menu_outside(ov.get_menu_outside() + 1);
            }
        };
        let close_popover = || {
            if ov.get_popover_open() {
                ov.set_popover_open(false);
                ov.set_popover_outside(ov.get_popover_outside() + 1);
            }
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let s = window.scale_factor();
                cursor.set((position.x as f32 / s, position.y as f32 / s));
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } => {
                app.global::<FocusState>().set_keyboard(false);
                hide_tip();
                let (x, y) = cursor.get();
                if ov.get_menu_open() && !inside(&ov.get_menu_rect(), x, y) {
                    close_menu();
                }
                if ov.get_popover_open() && !inside(&ov.get_popover_rect(), x, y) && !inside(&ov.get_popover_anchor(), x, y) {
                    close_popover();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                app.global::<FocusState>().set_keyboard(true);
                hide_tip();
            }
            WindowEvent::MouseWheel { .. } => hide_tip(),
            WindowEvent::Focused(false) => {
                hide_tip();
                close_menu();
                close_popover();
            }
            WindowEvent::Resized(_) => {
                close_menu();
                close_popover();
            }
            WindowEvent::CursorLeft { .. } => {
                cursor.set((f32::NAN, f32::NAN));
            }
            _ => {}
        }
        EventResult::Propagate
    });
}
