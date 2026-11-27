//! Tauri commands: the API the React UI calls. Each one hands over to the
//! method of the same name on `hangar_core::Hangar`. Sync commands run on
//! the main thread as before; slow local work goes to the blocking pool.

use hangar_core::branches::BranchList;
use hangar_core::error::{msg, AppResult};
use hangar_core::git::{AttachOutcome, FetchOutcome, GitStatus, PullOutcome, SubmoduleInfo};
use hangar_core::github::{Account, DeviceCode, GhRepo, PollResult};
use hangar_core::importer::ImportInspection;
use hangar_core::launch::Windows;
use hangar_core::meta::Section;
use hangar_core::naming::RepoRef;
use hangar_core::settings::Settings;
use hangar_core::system::{self, AppIcons, Environment};
use hangar_core::updates::{UpdateInfo, UpdateStatus};
use hangar_core::workspace::{FolderInspection, ProjectEntry, WorkspaceConfig, WorkspaceSummary};
use hangar_core::{CloneArgs, Hangar, ImportArgs, ImportResult, NewProjectArgs, WorkspaceView};
use std::sync::Arc;
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_opener::OpenerExt;

type R<T> = AppResult<T>;
type Core<'a> = State<'a, Arc<Hangar>>;

/// Runs slow local work (disk, git) off the async runtime's threads.
async fn blocking<T: Send + 'static>(core: &Core<'_>, f: impl FnOnce(&Hangar) -> R<T> + Send + 'static) -> R<T> {
    let core = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || f(&core)).await.map_err(|e| msg(format!("Background task failed: {e}")))?
}

// ---------- settings & environment ----------

#[tauri::command]
pub fn get_settings(core: Core<'_>) -> Settings {
    core.get_settings()
}

#[tauri::command]
pub fn set_github_client_id(core: Core<'_>, client_id: String) -> R<Settings> {
    core.set_github_client_id(&client_id)
}

/// The workspace list, with each one's name, state and project count.
#[tauri::command]
pub async fn list_workspaces(core: Core<'_>) -> R<Vec<WorkspaceSummary>> {
    blocking(&core, |c| Ok(c.list_workspaces())).await
}

#[tauri::command]
pub fn forget_workspace(core: Core<'_>, path: String) -> R<Settings> {
    core.forget_workspace(&path)
}

#[tauri::command]
pub fn environment(core: Core<'_>) -> Environment {
    core.environment()
}

// ---------- updates ----------

#[tauri::command]
pub fn update_status(core: Core<'_>) -> UpdateStatus {
    core.update_status()
}

#[tauri::command]
pub async fn check_for_update(core: Core<'_>) -> R<Option<UpdateInfo>> {
    core.check_for_update().await
}

/// Downloads the update and installs it while Hangar stays open; on success
/// Hangar exits and the new version starts. `window` is the one that asked;
/// after the restart Hangar reopens what it showed.
#[tauri::command]
pub async fn install_update(app: AppHandle, window: WebviewWindow, core: Core<'_>, windows: State<'_, Windows>) -> R<()> {
    let _exit = core.install_update(|| windows.showing_in(window.label())).await?;
    // At once, like closing the last window, but without letting each
    // window's close overwrite the workspace remembered for the restart.
    app.cleanup_before_exit();
    std::process::exit(0);
}

// ---------- workspace ----------

#[tauri::command]
pub fn inspect_folder(core: Core<'_>, path: String) -> FolderInspection {
    core.inspect_folder(&path)
}

#[tauri::command]
pub fn init_workspace(core: Core<'_>, path: String) -> R<WorkspaceView> {
    core.init_workspace(&path)
}

#[tauri::command]
pub fn open_workspace(core: Core<'_>, path: String) -> R<WorkspaceView> {
    core.open_workspace(&path)
}

#[tauri::command]
pub async fn scan_projects(core: Core<'_>, root: String) -> R<Vec<ProjectEntry>> {
    blocking(&core, move |c| c.scan_projects(&root)).await
}

#[tauri::command]
pub async fn git_status(core: Core<'_>, path: String) -> R<GitStatus> {
    blocking(&core, move |c| c.git_status(&path)).await
}

#[tauri::command]
pub async fn git_submodules(core: Core<'_>, path: String) -> R<Vec<SubmoduleInfo>> {
    blocking(&core, move |c| c.git_submodules(&path)).await
}

#[tauri::command]
pub async fn git_fetch(core: Core<'_>, path: String) -> R<FetchOutcome> {
    core.git_fetch(&path).await
}

/// Turn a "latest commit only" clone into a full one (all branches and history).
#[tauri::command]
pub async fn git_full_history(core: Core<'_>, path: String) -> R<()> {
    core.git_full_history(&path).await
}

#[tauri::command]
pub async fn git_pull(core: Core<'_>, path: String) -> R<PullOutcome> {
    core.git_pull(&path).await
}

// ---------- branches ----------

#[tauri::command]
pub async fn git_branches(core: Core<'_>, path: String) -> R<BranchList> {
    blocking(&core, move |c| c.git_branches(&path)).await
}

#[tauri::command]
pub async fn git_switch_branch(core: Core<'_>, path: String, name: String) -> R<()> {
    blocking(&core, move |c| c.git_switch_branch(&path, &name)).await
}

#[tauri::command]
pub async fn git_checkout_remote(core: Core<'_>, path: String, remote_branch: String) -> R<String> {
    blocking(&core, move |c| c.git_checkout_remote(&path, &remote_branch)).await
}

#[tauri::command]
pub async fn git_create_branch(core: Core<'_>, path: String, name: String, from: Option<String>, switch: bool) -> R<String> {
    blocking(&core, move |c| c.git_create_branch(&path, &name, from.as_deref(), switch)).await
}

#[tauri::command]
pub async fn git_update_branch(core: Core<'_>, path: String, name: String) -> R<PullOutcome> {
    core.git_update_branch(&path, &name).await
}

#[tauri::command]
pub async fn git_delete_branch(core: Core<'_>, path: String, name: String) -> R<()> {
    blocking(&core, move |c| c.git_delete_branch(&path, &name)).await
}

/// Put a repo's detached submodules on their branch (`only` = one submodule's folder).
#[tauri::command]
pub async fn attach_submodules(core: Core<'_>, path: String, only: Option<String>) -> R<Vec<AttachOutcome>> {
    blocking(&core, move |c| c.attach_submodules(&path, only.as_deref())).await
}

#[tauri::command]
pub async fn app_icons(core: Core<'_>) -> R<AppIcons> {
    blocking(&core, |c| Ok(c.app_icons())).await
}

// ---------- categories ----------

#[tauri::command]
pub fn add_category(core: Core<'_>, root: String, name: String, color: String) -> R<WorkspaceConfig> {
    core.add_category(&root, &name, &color)
}

#[tauri::command]
pub fn update_category(core: Core<'_>, root: String, id: String, name: String, color: String) -> R<WorkspaceConfig> {
    core.update_category(&root, &id, &name, &color)
}

#[tauri::command]
pub async fn delete_category(core: Core<'_>, root: String, id: String) -> R<WorkspaceConfig> {
    blocking(&core, move |c| c.delete_category(&root, &id)).await
}

#[tauri::command]
pub fn set_project_categories(core: Core<'_>, root: String, path: String, categories: Vec<String>) -> R<ProjectEntry> {
    core.set_project_categories(&root, &path, categories)
}

#[tauri::command]
pub fn set_project_name(core: Core<'_>, root: String, path: String, name: Option<String>) -> R<ProjectEntry> {
    core.set_project_name(&root, &path, name.as_deref())
}

// ---------- moving, archiving, adopting ----------

#[tauri::command]
pub async fn move_project(core: Core<'_>, root: String, path: String, target: Section) -> R<ProjectEntry> {
    blocking(&core, move |c| c.move_project(&root, &path, target)).await
}

#[tauri::command]
pub async fn unarchive_project(core: Core<'_>, root: String, path: String) -> R<ProjectEntry> {
    blocking(&core, move |c| c.unarchive_project(&root, &path)).await
}

#[tauri::command]
pub fn adopt_project(core: Core<'_>, root: String, path: String) -> R<ProjectEntry> {
    core.adopt_project(&root, &path)
}

// ---------- new project ----------

#[tauri::command]
pub fn suggest_folder_name(core: Core<'_>, name: String) -> String {
    core.suggest_folder_name(&name)
}

#[tauri::command]
pub fn create_project(core: Core<'_>, root: String, args: NewProjectArgs) -> R<ProjectEntry> {
    core.create_project(&root, args)
}

// ---------- clone ----------

#[tauri::command]
pub fn parse_repo(core: Core<'_>, input: String) -> Option<RepoRef> {
    core.parse_repo(&input)
}

#[tauri::command]
pub async fn clone_repo(core: Core<'_>, root: String, job_id: String, args: CloneArgs) -> R<ProjectEntry> {
    core.clone_repo(&root, &job_id, args).await
}

#[tauri::command]
pub fn cancel_job(core: Core<'_>, job_id: String) {
    core.cancel_job(&job_id)
}

// ---------- import ----------

#[tauri::command]
pub fn inspect_import(core: Core<'_>, path: String) -> R<ImportInspection> {
    core.inspect_import(&path)
}

#[tauri::command]
pub async fn import_project(core: Core<'_>, root: String, job_id: String, args: ImportArgs) -> R<ImportResult> {
    core.import_project(&root, &job_id, args).await
}

// ---------- GitHub ----------

#[tauri::command]
pub async fn github_account(core: Core<'_>) -> R<Option<Account>> {
    core.github_account().await
}

#[tauri::command]
pub async fn github_start_device(core: Core<'_>) -> R<DeviceCode> {
    core.github_start_device().await
}

#[tauri::command]
pub async fn github_poll_device(core: Core<'_>, device_code: String) -> R<PollResult> {
    core.github_poll_device(&device_code).await
}

#[tauri::command]
pub async fn github_sign_in_token(core: Core<'_>, token: String) -> R<Account> {
    core.github_sign_in_token(&token).await
}

#[tauri::command]
pub fn github_sign_out(core: Core<'_>) -> R<()> {
    core.github_sign_out()
}

#[tauri::command]
pub async fn github_search(core: Core<'_>, query: String) -> R<Vec<GhRepo>> {
    core.github_search(&query).await
}

#[tauri::command]
pub async fn github_branches(core: Core<'_>, owner: String, repo: String) -> R<Vec<String>> {
    core.github_branches(&owner, &repo).await
}

#[tauri::command]
pub async fn github_list_repos(core: Core<'_>) -> R<Vec<GhRepo>> {
    core.github_list_repos().await
}

// ---------- open in other apps ----------

#[tauri::command]
pub fn open_in_explorer(core: Core<'_>, path: String) -> R<()> {
    core.open_in_explorer(&path)
}

#[tauri::command]
pub fn open_in_vscode(core: Core<'_>, path: String) -> R<()> {
    core.open_in_vscode(&path)
}

#[tauri::command]
pub fn open_in_terminal(core: Core<'_>, path: String) -> R<()> {
    core.open_in_terminal(&path)
}

/// Through the opener plugin, as before (the core's `open_url` does the same
/// without Tauri).
#[tauri::command]
pub fn open_url(app: AppHandle, url: String) -> R<()> {
    system::require_https(&url)?;
    app.opener().open_url(url, None::<&str>).map_err(|e| msg(e.to_string()))
}
