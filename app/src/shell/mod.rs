//! The shell: boot and routing (App.tsx), the shared state every area reads (`Ctx`), window
//! controls and closing (with the close guard), toasts, the clipboard and links.
//! Owned by the foundation.

pub mod layers;
pub mod overlay;
pub mod toasts;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use hangar_core as core;
use slint::ComponentHandle;

use crate::bridge::Bridge;
use crate::convert;
use crate::jobs::Jobs;
use crate::ui::{self, App, AppWindow, Route};

pub use toasts::Kind as ToastKind;

/// What every area gets: the window, the backend, jobs, and the state areas share.
pub struct Ctx {
    pub app: slint::Weak<AppWindow>,
    pub bridge: Bridge,
    pub jobs: Rc<Jobs>,
    /// Per-window launch intents and what each window shows (hangar-core `launch::Windows`).
    pub windows: Arc<core::launch::Windows>,
    /// This window's label in `windows` ("main").
    pub label: String,
    state: RefCell<State>,
    workspace_listeners: RefCell<Vec<Rc<dyn Fn(&Rc<Ctx>)>>>,
    account_listeners: RefCell<Vec<Rc<dyn Fn()>>>,
}

#[derive(Default)]
struct State {
    settings: Option<core::settings::Settings>,
    env: Option<core::system::Environment>,
    ws: Option<core::WorkspaceView>,
    projects: Vec<core::workspace::ProjectEntry>,
    /// None = still loading; Some(None) = signed out.
    account: Option<Option<core::github::Account>>,
}

impl Ctx {
    /// The window (None once it's gone).
    pub fn app(&self) -> Option<AppWindow> {
        self.app.upgrade()
    }

    pub fn hangar(&self) -> &core::Hangar {
        &self.bridge.hangar
    }

    /// useToast(): ok / info stay 4.5 s, errors 10 s.
    pub fn toast(&self, kind: ToastKind, text: impl Into<String>) {
        if let Some(app) = self.app() {
            toasts::push(&app, kind, text.into());
        }
    }

    pub fn toast_error(&self, e: impl std::fmt::Display) {
        self.toast(ToastKind::Error, e.to_string());
    }

    // ---- shared state ----

    pub fn settings(&self) -> core::settings::Settings {
        self.state.borrow().settings.clone().unwrap_or_else(|| self.hangar().get_settings())
    }

    /// setSettings(s)
    pub fn set_settings(&self, s: core::settings::Settings) {
        if let Some(app) = self.app() {
            app.global::<App>().set_settings(convert::settings(&s));
        }
        self.state.borrow_mut().settings = Some(s);
    }

    pub fn env(&self) -> Option<core::system::Environment> {
        self.state.borrow().env.clone()
    }

    /// The open workspace.
    pub fn workspace(&self) -> Option<core::WorkspaceView> {
        self.state.borrow().ws.clone()
    }

    /// setWs({ ...ws, config }) after a category change.
    pub fn set_workspace_config(&self, config: core::workspace::WorkspaceConfig) {
        let view = {
            let mut st = self.state.borrow_mut();
            let Some(ws) = st.ws.as_mut() else { return };
            ws.config = config;
            ws.clone()
        };
        if let Some(app) = self.app() {
            app.global::<App>().set_ws(convert::workspace_view(&view));
        }
    }

    /// The open workspace's projects (kept by the workspace area).
    pub fn projects(&self) -> Vec<core::workspace::ProjectEntry> {
        self.state.borrow().projects.clone()
    }

    pub fn set_projects(&self, list: Vec<core::workspace::ProjectEntry>) {
        if let Some(app) = self.app() {
            app.global::<App>().set_projects(convert::model(list.iter().map(convert::project).collect()));
        }
        self.state.borrow_mut().projects = list;
    }

    /// The GitHub account: None while loading, Some(None) when signed out.
    pub fn account(&self) -> Option<Option<core::github::Account>> {
        self.state.borrow().account.clone()
    }

    /// setAccount(a) (also used for a failed load: `error`).
    pub fn set_account(&self, account: Option<Option<core::github::Account>>, error: Option<String>) {
        if let Some(app) = self.app() {
            let g = app.global::<App>();
            match (&account, &error) {
                (_, Some(e)) => {
                    g.set_account_state(ui::AccountState::Failed);
                    g.set_account_error(e.clone().into());
                }
                (None, _) => g.set_account_state(ui::AccountState::Loading),
                (Some(None), _) => g.set_account_state(ui::AccountState::SignedOut),
                (Some(Some(a)), _) => {
                    g.set_account(convert::account(a));
                    g.set_account_state(ui::AccountState::SignedIn);
                }
            }
            if error.is_none() {
                g.set_account_error("".into());
            }
        }
        self.state.borrow_mut().account = account;
    }

    /// Settings signed in or out (WorkspaceScreen's setAccount wrapper, which also drops Add
    /// project's cached repo list): set the account, then tell `on_account_replaced` listeners.
    pub fn replace_account(&self, account: Option<core::github::Account>) {
        self.set_account(Some(account), None);
        let ls: Vec<_> = self.account_listeners.borrow().clone();
        for f in ls {
            f();
        }
    }

    pub fn on_account_replaced(&self, f: impl Fn() + 'static) {
        self.account_listeners.borrow_mut().push(Rc::new(f));
    }

    /// Called whenever the open workspace changes (opened, switched, or closed: then
    /// `ctx.workspace()` is None). The workspace area loads its projects here.
    pub fn on_workspace_change(&self, f: impl Fn(&Rc<Ctx>) + 'static) {
        self.workspace_listeners.borrow_mut().push(Rc::new(f));
    }

    fn workspace_changed(self: &Rc<Self>) {
        let ls: Vec<_> = self.workspace_listeners.borrow().clone();
        for f in ls {
            f(self);
        }
    }

    // ---- navigation ----

    /// Show a workspace that was just opened or created (App.show-workspace).
    pub fn show_workspace(self: &Rc<Self>, view: core::WorkspaceView) {
        let Some(app) = self.app() else { return };
        let g = app.global::<App>();
        g.set_ws(convert::workspace_view(&view));
        app.set_window_title(core::launch::window_title(Some(&view.config.name)).into());
        self.windows.set_showing(&self.label, Some(view.root.clone()));
        {
            let mut st = self.state.borrow_mut();
            st.ws = Some(view);
            st.projects.clear();
        }
        g.set_projects(convert::model(Vec::new()));
        self.set_settings(self.hangar().get_settings());
        g.set_route(Route::Workspace);
        self.load_account();
        self.workspace_changed();
    }

    /// Close the workspace and show the start screen (onLeave).
    pub fn leave_workspace(self: &Rc<Self>) {
        let Some(app) = self.app() else { return };
        self.state.borrow_mut().ws = None;
        self.set_projects(Vec::new());
        app.set_window_title(core::launch::window_title(None).into());
        self.windows.set_showing(&self.label, None);
        app.global::<App>().set_route(Route::Picker);
        self.workspace_changed();
    }

    /// Open a workspace by path (switcher, picker): open_workspace, then show it.
    pub fn open_workspace(self: &Rc<Self>, path: &str) {
        match self.hangar().open_workspace(path) {
            Ok(view) => self.show_workspace(view),
            Err(e) => self.toast_error(e),
        }
    }

    /// WorkspaceScreen's mount: the GitHub account.
    fn load_account(self: &Rc<Self>) {
        self.set_account(None, None);
        let ctx = Rc::downgrade(self);
        self.bridge.run(
            |h| async move { h.github_account().await },
            move |res| {
                let Some(ctx) = ctx.upgrade() else { return };
                match res {
                    Ok(a) => ctx.set_account(Some(a), None),
                    Err(e) => ctx.set_account(Some(None), Some(e.to_string())),
                }
            },
        );
    }

    /// Close the window: through the close guard while jobs run (CloseGuard.tsx).
    pub fn request_close(self: &Rc<Self>) {
        let Some(app) = self.app() else { return };
        if self.jobs.is_empty() {
            self.quit();
        } else {
            let g = app.global::<ui::CloseGuardApi>();
            g.set_stopping(false);
            g.set_asking(true);
            layers::open_modal(&app, &g.get_layers());
        }
    }

    /// Close this window for good (getCurrentWindow().destroy()). The last window closing
    /// decides what a plain start reopens: its workspace, or the start screen. Hangar exits
    /// after the last one.
    pub fn quit(&self) {
        let showing = self.workspace().map(|w| w.root);
        self.windows.closed(&self.label);
        if !crate::windows::others_open(&self.label) {
            let _ = self.hangar().set_last_workspace(showing.as_deref());
        }
        if let Some(app) = self.app() {
            let _ = app.hide();
        }
        crate::windows::closed(&self.label);
    }
}

/// Is a dialog open (the screen behind it doesn't react)?
pub fn dialog_open(app: &AppWindow) -> bool {
    app.global::<ui::SetupApi>().get_open()
        || app.global::<ui::AddProjectApi>().get_open()
        || app.global::<ui::SettingsApi>().get_open()
        || app.global::<ui::UpdateApi>().get_dialog_open()
        || app.global::<ui::CloseGuardApi>().get_asking()
}

/// Build the context and wire the shell's callbacks. Call before the areas' `install`.
pub fn install(app: &AppWindow, bridge: Bridge, windows: Arc<core::launch::Windows>, label: &str) -> Rc<Ctx> {
    let ctx = Rc::new(Ctx {
        app: app.as_weak(),
        bridge,
        jobs: Jobs::new(),
        windows,
        label: label.to_string(),
        state: RefCell::new(State::default()),
        workspace_listeners: RefCell::new(Vec::new()),
        account_listeners: RefCell::new(Vec::new()),
    });
    let g = app.global::<App>();
    g.set_version(env!("CARGO_PKG_VERSION").into());

    toasts::install(app);
    layers::install(app);
    let weak = app.as_weak();
    let weak2 = app.as_weak();
    overlay::install(
        app,
        move || {
            if let Some(app) = weak.upgrade() {
                app.invoke_focus_window();
            }
        },
        move || {
            if let Some(app) = weak2.upgrade() {
                layers::cut_all(&app);
            }
        },
    );

    // jobs -> App.jobs
    {
        let weak = app.as_weak();
        let jobs = ctx.jobs.clone();
        ctx.jobs.on_change(move || {
            if let Some(app) = weak.upgrade() {
                let list = jobs.running().into_iter().map(|(id, label, cancellable)| ui::RunningJob { id: id as i32, label: label.into(), cancellable }).collect();
                app.global::<App>().set_jobs(convert::model(list));
            }
        });
    }

    // window controls and closing
    let weak = app.as_weak();
    g.on_minimize(move || {
        if let Some(app) = weak.upgrade() {
            app.window().set_minimized(true);
        }
    });
    let weak = app.as_weak();
    g.on_toggle_maximize(move || {
        if let Some(app) = weak.upgrade() {
            let max = app.window().is_maximized();
            app.window().set_maximized(!max);
        }
    });
    let c = Rc::downgrade(&ctx);
    g.on_close_window(move || {
        if let Some(ctx) = c.upgrade() {
            ctx.request_close();
        }
    });
    let c = Rc::downgrade(&ctx);
    app.window().on_close_requested(move || {
        if let Some(ctx) = c.upgrade() {
            ctx.request_close();
        }
        slint::CloseRequestResponse::KeepWindowShown
    });

    // services
    let c = Rc::downgrade(&ctx);
    g.on_copy_text(move |text| {
        if let Some(ctx) = c.upgrade()
            && !crate::platform::copy_text(&text)
        {
            ctx.toast_error("Couldn't copy to the clipboard.");
        }
    });
    let c = Rc::downgrade(&ctx);
    g.on_open_url(move |url| {
        if let Some(ctx) = c.upgrade()
            && let Err(e) = ctx.hangar().open_url(&url)
        {
            ctx.toast_error(e);
        }
    });

    // navigation
    let c = Rc::downgrade(&ctx);
    g.on_show_workspace(move |_view| {
        // The Slint value can't carry hangar-core's struct back; reopen by root.
        if let Some(ctx) = c.upgrade() {
            let root = _view.root.to_string();
            ctx.open_workspace(&root);
        }
    });
    let c = Rc::downgrade(&ctx);
    g.on_leave_workspace(move || {
        if let Some(ctx) = c.upgrade() {
            ctx.leave_workspace();
        }
    });
    let c = Rc::downgrade(&ctx);
    g.on_retry_boot(move || {
        if let Some(ctx) = c.upgrade() {
            boot(&ctx);
        }
    });

    // updates (Update.tsx's store): read the status, and again on every announcement
    {
        let weak = app.as_weak();
        let read = {
            let ctx = Rc::downgrade(&ctx);
            move || {
                let (Some(ctx), Some(app)) = (ctx.upgrade(), weak.upgrade()) else { return };
                let s = ctx.hangar().update_status();
                let g = app.global::<App>();
                g.set_update(convert::update_status(&s));
                g.set_update_loaded(true);
            }
        };
        let read = Rc::new(read);
        let r = read.clone();
        ctx.bridge.on_event(move |e| {
            if matches!(e, core::Event::UpdateAvailable(_)) {
                r();
            }
        });
        read();
    }

    ctx
}

/// App.tsx boot(): environment, settings and the launch intent, then the last (or asked-for)
/// workspace, the picker, or the blocker.
pub fn boot(ctx: &Rc<Ctx>) {
    let Some(app) = ctx.app() else { return };
    app.global::<App>().set_route(Route::Splash);
    let c = Rc::downgrade(ctx);
    let intent = ctx.windows.intent(&ctx.label);
    ctx.bridge.blocking(
        |h| (h.environment(), h.get_settings()),
        move |(env, settings)| {
            let Some(ctx) = c.upgrade() else { return };
            let Some(app) = ctx.app() else { return };
            let g = app.global::<App>();
            g.set_env(convert::environment(&env));
            ctx.state.borrow_mut().env = Some(env.clone());
            ctx.set_settings(settings.clone());
            // What the backend found out of sight while starting (settings it had to set aside).
            for text in core::logfile::take_told() {
                ctx.toast(ToastKind::Error, text);
            }

            // Jump list: a workspace, or "New window" (the start screen). A plain start
            // reopens the last workspace.
            let asked = intent.workspace.clone();
            let target = asked.clone().or(if intent.start_screen { None } else { settings.last_workspace.clone() });
            if env.ready
                && let Some(target) = target
            {
                let insp = ctx.hangar().inspect_folder(&target);
                if insp.is_workspace {
                    match ctx.hangar().open_workspace(&target) {
                        Ok(view) => {
                            ctx.show_workspace(view);
                            return;
                        }
                        Err(e) => {
                            g.set_boot_error(e.to_string().into());
                            g.set_route(Route::StartError);
                            return;
                        }
                    }
                } else if asked.is_some() {
                    ctx.toast_error(if insp.exists { format!("{target} isn't a Hangar workspace.") } else { format!("{target} isn't there any more.") });
                }
            }
            g.set_route(if env.ready { Route::Picker } else { Route::EnvBlocker });
            ctx.workspace_changed();
        },
    );
}
