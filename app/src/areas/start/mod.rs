//! Area "start": StartScreens.tsx (Splash, StartError, EnvBlocker, WorkspacePicker),
//! WorkspaceSwitcher.tsx, WorkspaceSetup.tsx, Update.tsx (UpdateButton, UpdateDialog,
//! MarkdownNotes, AboutTab) and CloseGuard.tsx. UI: ui/areas/start/.
//!
//! - picker: the landing page (list, Choose folder…, the setup card); landing: its background
//! - switcher: the top bar's workspace popover
//! - setup: WorkspaceSetupDialog (App.open-setup)
//! - update: App.update patches, UpdateDialog (App.open-update-dialog), the About tab's check
//! - close_guard: CloseGuard (the shell opens it while jobs run)
//! - util: StartUtil (util.ts helpers, MarkdownNotes' parser)
//! - testing: debug-only switches for states a development build can't reach

mod close_guard;
mod landing;
mod picker;
mod setup;
mod switcher;
mod testing;
mod update;
mod util;

use std::rc::Rc;

use hangar_core as core;

use crate::shell::Ctx;

pub fn install(ctx: &Rc<Ctx>) {
    let Some(app) = ctx.app() else { return };
    util::install(&app);
    landing::install(&app);
    picker::install(ctx, &app);
    switcher::install(ctx, &app);
    setup::install(ctx, &app);
    update::install(ctx, &app);
    close_guard::install(ctx, &app);
    testing::start_jobs(ctx);
    testing::open_dialog(ctx);
    testing::screen(ctx);
}

/// list_workspaces (blocks: it looks at every folder) off the UI thread.
fn load_list(ctx: &Rc<Ctx>, done: impl FnOnce(&Rc<Ctx>, Vec<core::workspace::WorkspaceSummary>) + 'static) {
    let c = Rc::downgrade(ctx);
    ctx.bridge.blocking(
        |h| h.list_workspaces(),
        move |list| {
            if let Some(ctx) = c.upgrade() {
                done(&ctx, list);
            }
        },
    );
}
