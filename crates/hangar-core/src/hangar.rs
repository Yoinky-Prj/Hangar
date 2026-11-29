//! [`Hangar`]: the app's backend in one value. It has one method per Tauri
//! command (same name, same arguments, same result and error text), so a UI
//! that ports a screen from `src/api.ts` calls `api.gitFetch(path)` as
//! `hangar.git_fetch(&path).await`.
//!
//! Threading, which every UI must follow:
//! - `async fn`s use the network (GitHub, the update feed). Await them on a
//!   tokio runtime; git work inside them already runs on tokio's blocking pool.
//! - plain `fn`s marked **Blocks** touch the disk or run git; call them off
//!   the UI thread (a worker thread or `tokio::task::spawn_blocking`).
//! - the rest read or write one small JSON file and return at once.

use crate::branches;
use crate::error::{io_ctx, msg, AppResult};
use crate::events::{Event, EventSink, JobEvent};
use crate::git::{self, AttachOutcome, FetchOutcome, GitStatus, ProgressFn, PullOutcome, SubmoduleInfo};
use crate::github::{self, Account, DeviceCode, GhRepo, PollResult};
use crate::importer::{self, ImportInspection, ImportReport};
use crate::meta::{clean_name, detect_remote, ProjectMeta, RemoteInfo, Section, Source, SourceKind};
use crate::naming::{self, RepoRef};
use crate::paths::Paths;
use crate::settings::{self, Settings};
use crate::system::{self, AppIcons, Environment};
use crate::updates::{self, ExitForUpdate, UpdateInfo, UpdateStatus, Updater};
use crate::workspace::{self, FolderInspection, ProjectEntry, WorkspaceConfig, WorkspaceSummary};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What opening or setting up a workspace returns.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceView {
    pub root: String,
    pub config: WorkspaceConfig,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NewProjectArgs {
    pub name: String,
    pub section: Section,
    pub init_git: bool,
    pub categories: Vec<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CloneArgs {
    /// owner/repo, a GitHub URL, or another git URL.
    pub input: String,
    pub section: Section,
    pub categories: Vec<String>,
    pub recurse_submodules: bool,
    pub folder: Option<String>,
    /// Display name; unset = show owner/repo.
    pub display_name: Option<String>,
    /// Branch to check out; unset = the remote's default branch.
    pub branch: Option<String>,
    /// Only the latest commit of that one branch.
    #[serde(default)]
    pub shallow: bool,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ImportArgs {
    pub source: String,
    pub section: Section,
    /// Folder name in the workspace.
    pub name: String,
    /// Display name; unset = show owner/repo (or the folder name).
    pub display_name: Option<String>,
    pub categories: Vec<String>,
    pub skip_regenerable: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub project: ProjectEntry,
    pub report: ImportReport,
}

pub struct Hangar {
    paths: Paths,
    http: reqwest::Client,
    /// Running clones and imports, by job id, with their cancel flags.
    jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Serializes GitHub token renewal (a refresh token only works once).
    gh_lock: tokio::sync::Mutex<()>,
    updates: Arc<Updater>,
    events: Arc<dyn EventSink>,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> AppResult<T> + Send + 'static) -> AppResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| msg(format!("Background task failed: {e}")))?
}

fn not_archive(s: Section) -> AppResult<()> {
    if s == Section::Archive {
        Err(msg("New projects go into Projects or Reference. Archive them afterwards."))
    } else {
        Ok(())
    }
}

impl Hangar {
    /// `version` is the running app's version (what updates compare against);
    /// `events` receives clone/import progress and the updater's news.
    /// Touches nothing on disk; call [`Hangar::enable_long_paths`] before any
    /// git work.
    pub fn new(paths: Paths, version: &str, events: Arc<dyn EventSink>) -> Self {
        Hangar {
            paths,
            http: github::client(),
            jobs: Mutex::new(HashMap::new()),
            gh_lock: tokio::sync::Mutex::new(()),
            updates: Arc::new(Updater::new(version)),
            events,
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// Lets the built-in git handle paths longer than Windows' 260-character
    /// limit: writes `<config>\git\config` (`core.longpaths = true`) and points
    /// libgit2's XDG config level at it, once per process. Call at startup
    /// before any git work, in the process that keeps running (after a
    /// second launch has handed over to the first).
    pub fn enable_long_paths(&self) {
        if let Some(dir) = self.paths.config_dir() {
            git::enable_long_paths(dir);
        }
    }

    /// A clone or import is running.
    pub fn busy(&self) -> bool {
        !self.jobs.lock().unwrap().is_empty()
    }

    async fn gh_token(&self) -> AppResult<Option<github::StoredToken>> {
        github::valid_token(&self.http, &self.gh_lock, self.paths.credential_service()).await
    }

    /// The access token for git and API calls that work without one too: a
    /// failed renewal just means going on signed out.
    async fn token(&self) -> Option<String> {
        self.gh_token().await.ok().flatten().map(|t| t.access_token)
    }

    fn start_job(&self, id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.jobs.lock().unwrap().insert(id.to_string(), flag.clone());
        flag
    }

    fn end_job(&self, id: &str) {
        self.jobs.lock().unwrap().remove(id);
    }

    fn job_progress(&self, job_id: &str) -> ProgressFn {
        let events = self.events.clone();
        let job_id = job_id.to_string();
        Arc::new(move |p| events.emit(Event::JobProgress(JobEvent { job_id: job_id.clone(), progress: p })))
    }

    // ---------- settings & environment ----------

    pub fn get_settings(&self) -> Settings {
        settings::load(&self.paths)
    }

    pub fn set_github_client_id(&self, client_id: &str) -> AppResult<Settings> {
        settings::set_client_id(&self.paths, client_id)
    }

    pub fn forget_workspace(&self, path: &str) -> AppResult<Settings> {
        settings::forget_workspace(&self.paths, path)
    }

    /// What a plain start reopens: call when the last window closes, with the
    /// workspace it showed (None: the start screen).
    pub fn set_last_workspace(&self, workspace: Option<&str>) -> AppResult<()> {
        settings::set_last_workspace(&self.paths, workspace)
    }

    /// **Blocks.** The workspace list, with each one's name, state and project count.
    pub fn list_workspaces(&self) -> Vec<WorkspaceSummary> {
        settings::load(&self.paths).workspaces.iter().map(|p| workspace::summarize(p)).collect()
    }

    /// **Blocks** (looks up programs on PATH and probes the credential store).
    pub fn environment(&self) -> Environment {
        system::detect()
    }

    // ---------- updates ----------

    pub fn update_status(&self) -> UpdateStatus {
        self.updates.status()
    }

    /// Checks the release feed now; a newer version also goes out as
    /// `Event::UpdateAvailable`.
    pub async fn check_for_update(&self) -> AppResult<Option<UpdateInfo>> {
        if !updates::installed() {
            return Err(msg("Only the installed Hangar updates itself."));
        }
        let found = self.updates.check().await?;
        if let Some(f) = &found {
            self.events.emit(Event::UpdateAvailable(f.clone()));
        }
        Ok(found)
    }

    /// Starts the hourly update checker (installed builds only). Call once at
    /// startup with the tokio runtime the checks should run on.
    pub fn watch_for_updates(&self, rt: tokio::runtime::Handle) {
        self.updates.watch(rt, self.events.clone());
    }

    /// Hangar was started again while running: check for an update now.
    pub fn check_for_update_soon(&self) {
        self.updates.check_now();
    }

    /// Downloads the update (`Event::UpdateProgress`), remembers the workspace
    /// `showing` returns (asked once the download is done) as the one to
    /// reopen, and runs the installer (`Event::UpdateInstalling`). On `Ok` the
    /// caller must exit the process at once; on `Err` nothing changed.
    pub async fn install_update(&self, showing: impl FnOnce() -> Option<String> + Send) -> AppResult<ExitForUpdate> {
        let pending = self.updates.pending_update().ok_or_else(|| msg("There's no update to install. Check again."))?;
        if self.busy() {
            return Err(msg("A clone or import is still running in a Hangar window. Let it finish, or cancel it, then update."));
        }
        let setup = self.updates.download(&pending, &*self.events).await?;
        let showing = showing();
        let _ = settings::set_last_workspace(&self.paths, showing.as_deref());
        updates::run_installer(&setup, &*self.events).await
    }

    // ---------- workspace ----------

    pub fn inspect_folder(&self, path: &str) -> FolderInspection {
        workspace::inspect_folder(Path::new(path))
    }

    pub fn init_workspace(&self, path: &str) -> AppResult<WorkspaceView> {
        let config = workspace::init_workspace(Path::new(path))?;
        self.remember_workspace(path);
        Ok(WorkspaceView { root: path.to_string(), config })
    }

    pub fn open_workspace(&self, path: &str) -> AppResult<WorkspaceView> {
        let config = workspace::load_config(Path::new(path))?;
        self.remember_workspace(path);
        Ok(WorkspaceView { root: path.to_string(), config })
    }

    /// Add the workspace to the settings and make it the one a plain start reopens. When
    /// the settings can't be read right now they are left alone, and the workspace opens all
    /// the same: it just isn't remembered this time (the log says so).
    fn remember_workspace(&self, path: &str) {
        if let Err(e) = settings::remember_workspace(&self.paths, path) {
            crate::logfile::note(format!("The workspace {path} is open but wasn't remembered: {e}"));
        }
    }

    /// **Blocks.** Every project folder in Projects, Reference and .archive.
    pub fn scan_projects(&self, root: &str) -> AppResult<Vec<ProjectEntry>> {
        // First: what a clone or import left when Hangar was cut off in the middle of it.
        // Those of the jobs running now are still being built.
        let running: Vec<String> = self.jobs.lock().unwrap().keys().map(|id| workspace::incoming_name(id)).collect();
        workspace::clear_incoming(Path::new(root), &|name| running.iter().any(|r| r == name));
        workspace::scan(Path::new(root))
    }

    // ---------- git ----------

    /// **Blocks.**
    pub fn git_status(&self, path: &str) -> AppResult<GitStatus> {
        git::status(Path::new(path))
    }

    /// **Blocks.**
    pub fn git_submodules(&self, path: &str) -> AppResult<Vec<SubmoduleInfo>> {
        git::submodules(Path::new(path))
    }

    /// **Blocks.** Put a repo's detached submodules on their branch (`only` = one submodule's folder).
    pub fn attach_submodules(&self, path: &str, only: Option<&str>) -> AppResult<Vec<AttachOutcome>> {
        git::attach_submodules(Path::new(path), only.map(Path::new))
    }

    pub async fn git_fetch(&self, path: &str) -> AppResult<FetchOutcome> {
        let token = self.token().await;
        let path = PathBuf::from(path);
        blocking(move || git::fetch_all(&path, token)).await
    }

    /// Turn a "latest commit only" clone into a full one (all branches and history).
    pub async fn git_full_history(&self, path: &str) -> AppResult<()> {
        let token = self.token().await;
        let path = PathBuf::from(path);
        blocking(move || git::full_history(&path, token)).await
    }

    pub async fn git_pull(&self, path: &str) -> AppResult<PullOutcome> {
        let token = self.token().await;
        let path = PathBuf::from(path);
        blocking(move || git::pull_ff(&path, token)).await
    }

    // ---------- branches ----------

    /// **Blocks.**
    pub fn git_branches(&self, path: &str) -> AppResult<branches::BranchList> {
        branches::list(Path::new(path))
    }

    /// **Blocks.**
    pub fn git_switch_branch(&self, path: &str, name: &str) -> AppResult<()> {
        branches::switch(Path::new(path), name)
    }

    /// **Blocks.** Returns the local branch's name.
    pub fn git_checkout_remote(&self, path: &str, remote_branch: &str) -> AppResult<String> {
        branches::checkout_remote(Path::new(path), remote_branch)
    }

    /// **Blocks.** Returns the new branch's name.
    pub fn git_create_branch(&self, path: &str, name: &str, from: Option<&str>, switch: bool) -> AppResult<String> {
        branches::create(Path::new(path), name, from, switch)
    }

    pub async fn git_update_branch(&self, path: &str, name: &str) -> AppResult<PullOutcome> {
        let token = self.token().await;
        let (path, name) = (PathBuf::from(path), name.to_string());
        blocking(move || branches::update(&path, &name, token)).await
    }

    /// **Blocks.**
    pub fn git_delete_branch(&self, path: &str, name: &str) -> AppResult<()> {
        branches::delete(Path::new(path), name)
    }

    /// **Blocks** (reads VS Code's logo from disk). Data URLs of other apps' icons.
    pub fn app_icons(&self) -> AppIcons {
        system::app_icons()
    }

    // ---------- categories ----------

    pub fn add_category(&self, root: &str, name: &str, color: &str) -> AppResult<WorkspaceConfig> {
        workspace::add_category(Path::new(root), name, color)
    }

    pub fn update_category(&self, root: &str, id: &str, name: &str, color: &str) -> AppResult<WorkspaceConfig> {
        workspace::update_category(Path::new(root), id, name, color)
    }

    /// **Blocks** (removes the category from every project's metadata).
    pub fn delete_category(&self, root: &str, id: &str) -> AppResult<WorkspaceConfig> {
        workspace::delete_category(Path::new(root), id)
    }

    pub fn set_project_categories(&self, root: &str, path: &str, categories: Vec<String>) -> AppResult<ProjectEntry> {
        workspace::set_categories(Path::new(root), Path::new(path), categories)
    }

    pub fn set_project_name(&self, root: &str, path: &str, name: Option<&str>) -> AppResult<ProjectEntry> {
        workspace::set_name(Path::new(root), Path::new(path), name)
    }

    // ---------- moving, archiving, adopting ----------

    /// **Blocks** (moves the folder).
    pub fn move_project(&self, root: &str, path: &str, target: Section) -> AppResult<ProjectEntry> {
        workspace::move_project(Path::new(root), Path::new(path), target)
    }

    /// **Blocks** (moves the folder).
    pub fn unarchive_project(&self, root: &str, path: &str) -> AppResult<ProjectEntry> {
        workspace::unarchive(Path::new(root), Path::new(path))
    }

    pub fn adopt_project(&self, root: &str, path: &str) -> AppResult<ProjectEntry> {
        workspace::adopt(Path::new(root), Path::new(path))
    }

    // ---------- new project ----------

    pub fn suggest_folder_name(&self, name: &str) -> String {
        naming::sanitize_component(name.trim())
    }

    pub fn create_project(&self, root: &str, args: NewProjectArgs) -> AppResult<ProjectEntry> {
        let root = PathBuf::from(root);
        workspace::require_workspace(&root)?;
        not_archive(args.section)?;
        if args.name.trim().is_empty() {
            return Err(msg("Give the project a name."));
        }
        let folder = naming::sanitize_component(args.name.trim());
        workspace::ensure_name_free(&root, &folder)?;
        let dest = workspace::section_dir(&root, args.section).join(&folder);
        std::fs::create_dir_all(&dest).map_err(|e| io_ctx(e, "create", &dest))?;
        if args.init_git {
            git::init_repo(&dest)?;
        }
        let mut m = ProjectMeta::new(
            args.section,
            Source { kind: SourceKind::New, remote: None, imported_from: None },
            args.categories,
        );
        m.name = clean_name(Some(&args.name));
        workspace::save_project_meta(&root, &dest, &m)?;
        workspace::project_entry(&root, &dest)
    }

    // ---------- clone ----------

    pub fn parse_repo(&self, input: &str) -> Option<RepoRef> {
        naming::parse_repo_input(input)
    }

    /// Clones into the workspace. Progress goes out as `Event::JobProgress`
    /// with this `job_id`; [`Hangar::cancel_job`] stops it and removes the
    /// half-cloned folder.
    pub async fn clone_repo(&self, root: &str, job_id: &str, args: CloneArgs) -> AppResult<ProjectEntry> {
        let root = PathBuf::from(root);
        workspace::require_workspace(&root)?;
        not_archive(args.section)?;
        let mut r = naming::parse_repo_input(&args.input)
            .ok_or_else(|| msg("That doesn't look like a repo. Use owner/repo or a GitHub URL."))?;

        // A failed renewal just means cloning without a sign-in; public repos still work.
        let token = if r.is_github() { self.token().await } else { None };
        if r.is_github() {
            // Get GitHub's canonical owner/name casing; fall back to what was typed if offline.
            match github::get_repo(&self.http, token.as_deref(), &r.owner, &r.repo).await {
                Ok(Some(g)) => r = RepoRef::new("github.com", &g.owner, &g.name),
                Ok(None) => {
                    return Err(msg(if token.is_some() {
                        format!("{}/{} wasn't found, or your account can't see it.", r.owner, r.repo)
                    } else {
                        format!("{}/{} wasn't found. If it's private, sign in to GitHub in Settings first.", r.owner, r.repo)
                    }))
                }
                Err(_) => {}
            }
        }

        let folder = match args.folder.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(f) => naming::sanitize_component(f),
            None => r.folder_name(),
        };
        workspace::ensure_name_free(&root, &folder)?;
        let dest = workspace::section_dir(&root, args.section).join(&folder);

        // Built under another name next to `dest` and moved there when it is whole, so a
        // clone that is cut off never looks like a project (workspace::incoming_dir).
        let incoming = workspace::incoming_dir(&root, args.section, job_id);
        let cancel = self.start_job(job_id);
        let on = self.job_progress(job_id);
        let url = r.clone_url();
        let dest2 = dest.clone();
        let recurse = args.recurse_submodules;
        let branch = args.branch.clone();
        let shallow = args.shallow;
        let result = blocking(move || {
            let _ = git::remove_dir_all_force(&incoming);
            git::clone_repo(&url, &incoming, token, recurse, branch.as_deref(), shallow, cancel, on)?;
            workspace::place_incoming(&incoming, &dest2)
        })
        .await;
        self.end_job(job_id);
        result?;

        let remote: RemoteInfo = (&r).into();
        let display = clean_name(args.display_name.as_deref());
        let m = match workspace::find_previous(&root, &r.key()) {
            Some(mut prev) => {
                prev.section = args.section;
                prev.archived_from = None;
                prev.archived_at = None;
                if !args.categories.is_empty() {
                    prev.categories = args.categories;
                }
                if display.is_some() {
                    prev.name = display;
                }
                prev.source.remote = Some(remote);
                prev
            }
            None => {
                let mut m = ProjectMeta::new(
                    args.section,
                    Source { kind: SourceKind::Clone, remote: Some(remote), imported_from: None },
                    args.categories,
                );
                m.name = display;
                m
            }
        };
        workspace::save_project_meta(&root, &dest, &m)?;
        workspace::project_entry(&root, &dest)
    }

    /// Asks a running clone or import to stop (it cleans up after itself).
    pub fn cancel_job(&self, job_id: &str) {
        if let Some(f) = self.jobs.lock().unwrap().get(job_id) {
            f.store(true, Ordering::Relaxed);
        }
    }

    // ---------- import ----------

    pub fn inspect_import(&self, path: &str) -> AppResult<ImportInspection> {
        importer::inspect(Path::new(path))
    }

    /// Copies a folder into the workspace. Progress goes out as
    /// `Event::JobProgress` with this `job_id`; [`Hangar::cancel_job`] stops it.
    pub async fn import_project(&self, root: &str, job_id: &str, args: ImportArgs) -> AppResult<ImportResult> {
        let root = PathBuf::from(root);
        workspace::require_workspace(&root)?;
        not_archive(args.section)?;
        let src = PathBuf::from(&args.source);
        if let (Ok(cs), Ok(cr)) = (std::fs::canonicalize(&src), std::fs::canonicalize(&root)) {
            if cs.starts_with(&cr) {
                return Err(msg("That folder is already inside this workspace. Use Adopt instead."));
            }
        }
        let folder = naming::sanitize_component(args.name.trim());
        if folder == "_" {
            return Err(msg("Give the project a name."));
        }
        workspace::ensure_name_free(&root, &folder)?;
        let dest = workspace::section_dir(&root, args.section).join(&folder);

        // Copied under another name next to `dest` and moved there when it is whole, as a
        // clone is (workspace::incoming_dir).
        let incoming = workspace::incoming_dir(&root, args.section, job_id);
        let cancel = self.start_job(job_id);
        let on = self.job_progress(job_id);
        let (src2, dest2, skip) = (src.clone(), dest.clone(), args.skip_regenerable);
        let result = blocking(move || {
            let _ = git::remove_dir_all_force(&incoming);
            let report = importer::copy_project(&src2, &incoming, skip, cancel, on)?;
            workspace::place_incoming(&incoming, &dest2)?;
            Ok(report)
        })
        .await;
        self.end_job(job_id);
        let report = result?;

        let remote = detect_remote(&dest);
        let prev = remote.as_ref().and_then(|r| workspace::find_previous(&root, &r.key()));
        let source = Source {
            kind: SourceKind::Import,
            remote: remote.as_ref().map(Into::into),
            imported_from: Some(src.to_string_lossy().to_string()),
        };
        let display = clean_name(args.display_name.as_deref());
        let m = match prev {
            Some(mut p) => {
                p.section = args.section;
                p.archived_from = None;
                p.archived_at = None;
                if !args.categories.is_empty() {
                    p.categories = args.categories;
                }
                if display.is_some() {
                    p.name = display;
                }
                p.source = source;
                p
            }
            None => {
                let mut m = ProjectMeta::new(args.section, source, args.categories);
                m.name = display;
                m
            }
        };
        workspace::save_project_meta(&root, &dest, &m)?;
        Ok(ImportResult { project: workspace::project_entry(&root, &dest)?, report })
    }

    // ---------- GitHub ----------

    /// The signed-in account, or None when signed out.
    pub async fn github_account(&self) -> AppResult<Option<Account>> {
        match self.gh_token().await? {
            None => Ok(None),
            Some(t) => Ok(Some(github::account(&self.http, &t).await?)),
        }
    }

    /// The OAuth App the device-code sign-in goes through: the user's own, when the settings
    /// have its client ID, otherwise Hangar's (`github::CLIENT_ID`).
    fn client_id(&self) -> String {
        settings::load(&self.paths).github_client_id.filter(|id| !id.trim().is_empty()).unwrap_or_else(|| github::CLIENT_ID.to_string())
    }

    pub async fn github_start_device(&self) -> AppResult<DeviceCode> {
        let id = self.client_id();
        github::start_device(&self.http, &id).await
    }

    /// Poll every `DeviceCode::interval` seconds (longer after `SlowDown`).
    pub async fn github_poll_device(&self, device_code: &str) -> AppResult<PollResult> {
        let id = self.client_id();
        github::poll_device(&self.http, self.paths.credential_service(), &id, device_code).await
    }

    pub async fn github_sign_in_token(&self, token: &str) -> AppResult<Account> {
        github::sign_in_with_token(&self.http, self.paths.credential_service(), token).await
    }

    pub fn github_sign_out(&self) -> AppResult<()> {
        github::clear_token(self.paths.credential_service())
    }

    pub async fn github_search(&self, query: &str) -> AppResult<Vec<GhRepo>> {
        let token = self.token().await;
        github::search_repos(&self.http, token.as_deref(), query).await
    }

    pub async fn github_branches(&self, owner: &str, repo: &str) -> AppResult<Vec<String>> {
        let token = self.token().await;
        github::list_branches(&self.http, token.as_deref(), owner, repo).await
    }

    pub async fn github_list_repos(&self) -> AppResult<Vec<GhRepo>> {
        let t = self.gh_token().await?.ok_or_else(|| msg("Sign in to GitHub first."))?;
        github::list_repos(&self.http, &t.access_token).await
    }

    // ---------- open in other apps ----------

    pub fn open_in_explorer(&self, path: &str) -> AppResult<()> {
        system::open_in_explorer(Path::new(path))
    }

    pub fn open_in_vscode(&self, path: &str) -> AppResult<()> {
        system::open_in_vscode(Path::new(path))
    }

    pub fn open_in_terminal(&self, path: &str) -> AppResult<()> {
        system::open_in_terminal(Path::new(path))
    }

    /// Opens an https link in the default browser.
    pub fn open_url(&self, url: &str) -> AppResult<()> {
        system::open_url(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NoEvents;

    /// None of these tests write settings, and none calls `enable_long_paths`
    /// (git's own long-path test does, once per process).
    fn test_paths() -> Paths {
        Paths::new(std::env::temp_dir().join("hangar-test-git-config"), "io.hangar.desktop.core-test")
    }

    fn hangar() -> Hangar {
        Hangar::new(test_paths(), "0.1.0", Arc::new(NoEvents))
    }

    #[test]
    fn sign_in_goes_through_hangars_own_app_unless_the_settings_name_another() {
        let t = tempfile::tempdir().unwrap();
        let h = Hangar::new(Paths::new(t.path(), "io.hangar.desktop.core-test"), "0.1.0", Arc::new(NoEvents));
        assert_eq!(h.client_id(), github::CLIENT_ID);
        h.set_github_client_id(" Ov23liMyOwnApp ").unwrap();
        assert_eq!(h.client_id(), "Ov23liMyOwnApp");
        // Cleared again: back to Hangar's.
        h.set_github_client_id("").unwrap();
        assert_eq!(h.client_id(), github::CLIENT_ID);
    }

    #[test]
    fn new_projects_never_go_to_the_archive() {
        let t = tempfile::tempdir().unwrap();
        let ws = t.path().join("ws");
        workspace::init_workspace(&ws).unwrap();
        let h = hangar();
        let args = NewProjectArgs { name: "x".into(), section: Section::Archive, init_git: false, categories: vec![] };
        let e = h.create_project(&ws.to_string_lossy(), args).unwrap_err();
        assert_eq!(e.to_string(), "New projects go into Projects or Reference. Archive them afterwards.");
    }

    #[test]
    fn creates_a_project_with_git_and_a_display_name() {
        let t = tempfile::tempdir().unwrap();
        let ws = t.path().join("ws");
        workspace::init_workspace(&ws).unwrap();
        let h = hangar();
        let args =
            NewProjectArgs { name: " My App ".into(), section: Section::Projects, init_git: true, categories: vec![] };
        let p = h.create_project(&ws.to_string_lossy(), args).unwrap();
        assert!(p.is_git && p.managed);
        assert_eq!(p.meta.as_ref().and_then(|m| m.name.as_deref()), Some("My App"));
        let st = h.git_status(&p.path).unwrap();
        assert!(st.unborn);
        let err = h
            .create_project(
                &ws.to_string_lossy(),
                NewProjectArgs { name: "".into(), section: Section::Projects, init_git: false, categories: vec![] },
            )
            .unwrap_err();
        assert_eq!(err.to_string(), "Give the project a name.");
    }

    #[test]
    fn jobs_are_cancelled_by_id() {
        let h = hangar();
        assert!(!h.busy());
        let flag = h.start_job("j1");
        assert!(h.busy());
        h.cancel_job("other");
        assert!(!flag.load(Ordering::Relaxed));
        h.cancel_job("j1");
        assert!(flag.load(Ordering::Relaxed));
        h.end_job("j1");
        assert!(!h.busy());
    }

    #[test]
    fn job_progress_goes_to_the_sink_with_its_id() {
        let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
        let sink = seen.clone();
        let h = Hangar::new(test_paths(), "0.1.0", Arc::new(move |e: Event| sink.lock().unwrap().push(e)));
        (h.job_progress("j7"))(git::JobProgress { stage: "receiving".into(), current: 1, total: 2, bytes: 3, detail: None });
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(matches!(&seen[0], Event::JobProgress(j) if j.job_id == "j7" && j.progress.current == 1), "{seen:?}");
    }
}
