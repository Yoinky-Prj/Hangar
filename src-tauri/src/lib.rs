//! The Tauri shell around `hangar-core`: windows, WebView2 workarounds, the
//! single-instance handoff, and the commands the React UI calls.

mod commands;
mod launch;
mod resize;

use hangar_core::launch::{Intent, Windows};
use hangar_core::{jumplist, updates, Event, EventSink, Hangar, Paths};
use std::sync::{Arc, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

/// Sends the backend's events to every window, under the names and with the
/// payloads `src/api.ts` listens for.
#[derive(Default)]
struct TauriEvents(OnceLock<AppHandle>);

impl EventSink for TauriEvents {
    fn emit(&self, event: Event) {
        // Set in `setup`, before anything can emit.
        let Some(app) = self.0.get() else { return };
        let name = event.name();
        let _ = match event {
            Event::JobProgress(job) => app.emit(name, job),
            Event::UpdateAvailable(info) => app.emit(name, info),
            Event::UpdateProgress { done, total } => app.emit(name, (done, total)),
            Event::UpdateInstalling => app.emit(name, ()),
        };
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    updates::finish_update();
    jumplist::init_process();
    let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    let events = Arc::new(TauriEvents::default());
    // The folders and credential entry Tauri's identifier gives
    // (%APPDATA%\io.hangar.desktop).
    let core = Arc::new(Hangar::new(
        Paths::for_identifier(&context.config().identifier),
        &context.package_info().version.to_string(),
        events.clone(),
    ));
    tauri::Builder::default()
        // First, so a second launch hands over its arguments before anything starts.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| launch::second_launch(app, argv)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let _ = events.0.set(app.handle().clone());
            let core = app.state::<Arc<Hangar>>();
            // Before any git work: let the built-in git handle long paths.
            core.enable_long_paths();
            // Jump-list launches: `--workspace <path>` or `--new-window`.
            let args: Vec<String> = std::env::args().skip(1).collect();
            app.state::<Windows>().set_intent("main", Intent::from_launch(hangar_core::launch::parse(&args)));
            jumplist::repair_shortcuts();
            jumplist::refresh(core.get_settings().workspaces);
            core.watch_for_updates(tauri::async_runtime::handle().inner().clone());
            // The window starts hidden so it never flashes white; the UI shows
            // it after its first frame. Safety net in case that never happens.
            if let Some(w) = app.get_webview_window("main") {
                launch::tag_window(&w);
                resize::smooth(&w);
                launch::show_fallback(w);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::Focused(true) => window.state::<Windows>().focused(window.label()),
            tauri::WindowEvent::ThemeChanged(_) => {
                if let Some(w) = window.app_handle().get_webview_window(window.label()) {
                    resize::match_theme(&w);
                }
            }
            tauri::WindowEvent::Destroyed => {
                let st = window.state::<Windows>();
                let showed = st.showing_in(window.label());
                st.closed(window.label());
                // The last window closing decides what a plain start
                // reopens: its workspace, or the start screen.
                let app = window.app_handle();
                if !app.webview_windows().keys().any(|l| l != window.label()) {
                    let _ = app.state::<Arc<Hangar>>().set_last_workspace(showed.as_deref());
                }
            }
            _ => {}
        })
        .manage(core)
        .manage(Windows::default())
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::set_github_client_id,
            commands::forget_workspace,
            commands::list_workspaces,
            launch::launch_intent,
            launch::set_window_workspace,
            commands::environment,
            commands::update_status,
            commands::check_for_update,
            commands::install_update,
            commands::inspect_folder,
            commands::init_workspace,
            commands::open_workspace,
            commands::scan_projects,
            commands::git_status,
            commands::git_submodules,
            commands::attach_submodules,
            commands::git_fetch,
            commands::git_pull,
            commands::git_full_history,
            commands::git_branches,
            commands::git_switch_branch,
            commands::git_checkout_remote,
            commands::git_create_branch,
            commands::git_update_branch,
            commands::git_delete_branch,
            commands::github_branches,
            commands::github_search,
            commands::app_icons,
            commands::add_category,
            commands::update_category,
            commands::delete_category,
            commands::set_project_categories,
            commands::set_project_name,
            commands::move_project,
            commands::unarchive_project,
            commands::adopt_project,
            commands::suggest_folder_name,
            commands::create_project,
            commands::parse_repo,
            commands::clone_repo,
            commands::cancel_job,
            commands::inspect_import,
            commands::import_project,
            commands::github_account,
            commands::github_start_device,
            commands::github_poll_device,
            commands::github_sign_in_token,
            commands::github_sign_out,
            commands::github_list_repos,
            commands::open_in_explorer,
            commands::open_in_vscode,
            commands::open_in_terminal,
            commands::open_url,
        ])
        .run(context)
        .expect("error while running Hangar");
}
