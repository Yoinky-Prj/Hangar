//! Closing animations for the floating layers: the dialogs, the context menu, the workspace
//! switcher and the colour picker (toasts: toasts.rs; the tooltip: TooltipLayer). A deliberate
//! change from React, where these unmount at once.
//!
//! Each layer is drawn from a model of its instances, `[Layer]` in its API global
//! (`for l in SettingsApi.layers: SettingsDialog { closing: l.closing; }`):
//! - `open` adds a row, a fresh instance. One still animating out goes at once: a reopened
//!   layer replaces it.
//! - `close` marks the open row `closing`, so its entrance plays backwards (Theme.exit-*), and
//!   removes the row when that's over. The caller changes the layer's own state (its `open`
//!   flag) at the same time: only the picture lingers.
//! - `cut` drops the closing rows. src/shell/overlay.rs calls `cut_all` on every press, wheel
//!   and key before Slint handles it, so a closing layer takes no input and the input lands on
//!   what's under it.
//!
//! With reduce motion the exits are 0 ms: a closing instance is invisible at once and goes at
//! the next turn of the event loop. Never sooner: `close` is often called from the instance's own
//! callback (a menu's pick, a dialog's button), which still runs after it returns.

use std::cell::Cell;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::ui::{AddProjectApi, AppWindow, CloseGuardApi, Layer, SettingsApi, SetupApi, SwitcherApi, Theme, UpdateApi, WorkspaceApi};

/// The dialogs' models (for handing the backdrop over).
fn modals(app: &AppWindow) -> [ModelRc<Layer>; 5] {
    [
        app.global::<SetupApi>().get_layers(),
        app.global::<AddProjectApi>().get_layers(),
        app.global::<SettingsApi>().get_layers(),
        app.global::<UpdateApi>().get_layers(),
        app.global::<CloseGuardApi>().get_layers(),
    ]
}

thread_local! {
    static NEXT: Cell<i32> = const { Cell::new(1) };
}

/// Which exit a layer plays (its duration is Theme.exit-*, 0 with reduce motion).
#[derive(Clone, Copy, Debug)]
pub enum Exit {
    /// Dialogs: modal-in backwards, the backdrop fading.
    Modal,
    /// Menus and popovers: pop-in backwards.
    Pop,
}

impl Exit {
    pub fn ms(self, app: &AppWindow) -> i64 {
        let t = app.global::<Theme>();
        match self {
            Exit::Modal => t.get_exit_modal(),
            Exit::Pop => t.get_exit_pop(),
        }
    }
}

/// A frame past the exit, so its last frame (fully transparent) is drawn before the instance goes.
const SLACK_MS: u64 = 20;

fn rows(m: &ModelRc<Layer>) -> Option<&VecModel<Layer>> {
    m.as_any().downcast_ref::<VecModel<Layer>>()
}

fn find(v: &VecModel<Layer>, f: impl Fn(&Layer) -> bool) -> Option<(usize, Layer)> {
    (0..v.row_count()).find_map(|i| v.row_data(i).filter(|l| f(l)).map(|l| (i, l)))
}

/// Give every layer its model. Once per window, before the areas install.
pub fn install(app: &AppWindow) {
    let new = || ModelRc::new(VecModel::<Layer>::default());
    app.global::<SetupApi>().set_layers(new());
    app.global::<AddProjectApi>().set_layers(new());
    app.global::<SettingsApi>().set_layers(new());
    app.global::<SettingsApi>().set_picker_layers(new());
    app.global::<UpdateApi>().set_layers(new());
    app.global::<CloseGuardApi>().set_layers(new());
    app.global::<SwitcherApi>().set_layers(new());
    app.global::<WorkspaceApi>().set_menu_layers(new());
}

fn all(app: &AppWindow) -> [ModelRc<Layer>; 8] {
    [
        app.global::<SetupApi>().get_layers(),
        app.global::<AddProjectApi>().get_layers(),
        app.global::<SettingsApi>().get_layers(),
        app.global::<SettingsApi>().get_picker_layers(),
        app.global::<UpdateApi>().get_layers(),
        app.global::<CloseGuardApi>().get_layers(),
        app.global::<SwitcherApi>().get_layers(),
        app.global::<WorkspaceApi>().get_menu_layers(),
    ]
}

/// The layer opens: a fresh instance on top; one still animating out goes now. Nothing
/// happens when it's open already.
pub fn open(m: &ModelRc<Layer>) {
    open_row(m, false);
}

/// A dialog opens. When another dialog is still animating out (it closed as this one opened:
/// Add project's "Create one" opening Settings), the backdrop passes from that one to this one
/// rather than fading out under one fading in (which would darken the window for a moment):
/// the closing one drops its backdrop and this one's starts at full.
pub fn open_modal(app: &AppWindow, m: &ModelRc<Layer>) {
    let me = rows(m).map(|v| v as *const VecModel<Layer>);
    let mut handover = false;
    for o in modals(app) {
        let Some(v) = rows(&o) else { continue };
        if Some(v as *const VecModel<Layer>) == me {
            continue;
        }
        for i in 0..v.row_count() {
            if let Some(mut l) = v.row_data(i)
                && l.closing
            {
                l.handover = true;
                v.set_row_data(i, l);
                handover = true;
            }
        }
    }
    open_row(m, handover);
}

fn open_row(m: &ModelRc<Layer>, handover: bool) {
    let Some(v) = rows(m) else { return };
    if find(v, |l| !l.closing).is_some() {
        return;
    }
    cut(m);
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    v.push(Layer { id, closing: false, handover });
}

/// The open instance closes (only when it's `id`, if given): it animates out for `exit_ms`,
/// then goes (see above for 0). Returns whether there was one to close.
pub fn close(m: &ModelRc<Layer>, id: Option<i32>, exit_ms: i64) -> bool {
    let Some(v) = rows(m) else { return false };
    let Some((i, mut l)) = find(v, |l| !l.closing && id.is_none_or(|id| l.id == id)) else {
        return false;
    };
    l.closing = true;
    l.handover = false;
    let gone = l.id;
    v.set_row_data(i, l);
    let m = m.clone();
    let ms = if exit_ms > 0 { exit_ms as u64 + SLACK_MS } else { 0 };
    slint::Timer::single_shot(Duration::from_millis(ms), move || {
        if let Some(v) = rows(&m)
            && let Some((i, _)) = find(v, |l| l.id == gone)
        {
            v.remove(i);
        }
    });
    true
}

/// Open or close a layer with its exit (the caller sets the layer's flag alongside).
pub fn show(app: &AppWindow, m: &ModelRc<Layer>, open: bool, exit: Exit) {
    if open {
        match exit {
            Exit::Modal => open_modal(app, m),
            Exit::Pop => self::open(m),
        }
    } else {
        close(m, None, exit.ms(app));
    }
}

/// Drop the instances that are animating out.
pub fn cut(m: &ModelRc<Layer>) {
    let Some(v) = rows(m) else { return };
    while let Some((i, _)) = find(v, |l| l.closing) {
        v.remove(i);
    }
}

/// A press, wheel or key is coming (src/shell/overlay.rs): every closing layer and toast goes
/// now, so the input reaches what's under them.
pub fn cut_all(app: &AppWindow) {
    for m in all(app) {
        cut(&m);
    }
    super::toasts::cut(app);
}
