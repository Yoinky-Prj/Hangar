# hangar-core

Hangar's backend as a plain Rust library with no `tauri` dependency:
workspaces and project metadata, git (bundled libgit2, no system git), GitHub
(device-flow sign-in, repo search and listing, the token in the OS credential
store), app settings, the environment check, updates, the Windows jump list
and launch arguments.

The app (`app/`, Slint) calls it directly. Until the cut-over (phase 2b) the
Tauri app used it too (`src-tauri`, now removed; its `commands.rs` was a thin
wrapper around this crate), which is why the API mirrors the Tauri commands.

Behaviour, files, JSON and error texts are the ones the Tauri app always had,
so an installed Tauri version's settings, workspaces and sign-in carry over.

## Using it

```toml
[dependencies]
hangar-core = { path = "../crates/hangar-core" }
```

There's no Cargo workspace (yet; a planned clean-up): `app/` builds this crate
into its own `target/`. `Cargo.lock` here was seeded from the Tauri app's lock;
keep it in step with `app/Cargo.lock` when you change dependencies (no package
here should differ in version from the app's lock).
`cargo test` here runs the unit tests; `cargo test -- --ignored` adds three
that clone and query real GitHub repos (read-only, unauthenticated).

Everything is reachable from one value, [`Hangar`](src/hangar.rs). It has one
method per (former) Tauri command, with the command's name, arguments, result
type and error text, which is how the React UI's calls (its `src/api.ts`, in
the git history) mapped across when the screens were ported:
`api.gitFetch(path)` is `hangar.git_fetch(&path).await`, `api.cloneRepo(root,
jobId, args)` is `hangar.clone_repo(&root, &job_id, args).await`. The result
types are the Rust structs the React UI receives as JSON (field names are the
snake_case form of the camelCase keys in `api.ts`). The modules underneath
(`git`, `workspace`, ...) are public too.

### Startup, in this order

```rust
use hangar_core::{jumplist, launch, logfile, updates, Hangar, Paths};
use std::sync::Arc;

logfile::init(&Paths::standard(), APP_VERSION);   // first: the log file, and every panic written to it
updates::finish_update();          // then: finishes an update that just ran (--after-update <pid>)
jumplist::init_process();          // before any window exists: Hangar's taskbar app ID
let events: Arc<dyn hangar_core::EventSink> = Arc::new(|e: hangar_core::Event| { /* to the UI */ });
let hangar = Arc::new(Hangar::new(Paths::standard(), APP_VERSION, events));  // touches nothing on disk
// single-instance check here: a second launch hands its arguments over and exits
hangar.enable_long_paths();        // before any git work
let windows = launch::Windows::default();
let args: Vec<String> = std::env::args().skip(1).collect();
windows.set_intent("main", launch::Intent::from_launch(launch::parse(&args)));
jumplist::repair_shortcuts();
jumplist::refresh(hangar.get_settings().workspaces);
hangar.watch_for_updates(tokio_runtime.handle().clone());   // installed builds only; no-op otherwise
// for every window, on the UI thread, before it is shown:
jumplist::tag_window(hwnd);        // the window's Win32 HWND as isize
```

- `APP_VERSION` is what updates compare against: the app passes its Cargo
  version (`CARGO_PKG_VERSION`), which a release's build sets from the
  release's tag.
- `enable_long_paths` writes `<config>\git\config` (`core.longpaths = true`)
  and points libgit2's XDG config level at it, once per process. Only the
  process that keeps running should call it; the Tauri app does it in
  `setup`, after the single-instance plugin has sent a second launch away.
- The Tauri app keeps `"main"` as the first window's label and gets later
  labels from `Windows::next_label()` ("w1", "w2", ...). Any labels work.

## Threading: what blocks

Three kinds of call. The method docs say which kind each one is.

| Kind | Rule | Methods |
| --- | --- | --- |
| **Async** (network) | `.await` on a tokio runtime (reqwest needs one). Git work inside them already runs on tokio's blocking pool. | `git_fetch`, `git_pull`, `git_full_history`, `git_update_branch`, `clone_repo`, `import_project`, `check_for_update`, `install_update`, every `github_*` except `github_sign_out` |
| **Blocks** (git, scanning, moving folders) | Never on the UI thread: a worker thread or `tokio::task::spawn_blocking`. Can take seconds on big repos or slow disks. | `list_workspaces`, `scan_projects`, `git_status`, `git_submodules`, `attach_submodules`, `git_branches`, `git_switch_branch`, `git_checkout_remote`, `git_create_branch`, `git_delete_branch`, `delete_category`, `move_project`, `unarchive_project`, `environment`, `app_icons` |
| **Quick** | Read or write one or two small JSON files (or start another program) and return. The Tauri app runs these on its main thread. | everything else: `get_settings`, `set_github_client_id`, `forget_workspace`, `set_last_workspace`, `update_status`, `inspect_folder`, `init_workspace`, `open_workspace`, `add_category`, `update_category`, `set_project_categories`, `set_project_name`, `adopt_project`, `suggest_folder_name`, `create_project`, `parse_repo`, `cancel_job`, `inspect_import`, `github_sign_out`, `open_in_explorer`, `open_in_vscode`, `open_in_terminal`, `open_url`, `enable_long_paths`, `watch_for_updates`, `check_for_update_soon` |

`Hangar` is `Send + Sync`; share it as `Arc<Hangar>`. Async methods borrow
`&self`, so spawn them with an `Arc` clone moved into the task:

```rust
let h = hangar.clone();
rt.spawn(async move {
    let result = h.git_fetch(&path).await;
    // hand `result` to the UI thread (Slint: slint::invoke_from_event_loop)
});
```

The GitHub token is read from the credential store, and renewed first if it
is about to expire, inside each call that needs it; renewals are serialized
inside `Hangar` (a refresh token works once). In calls that also work signed
out (fetch, pull, clone, search, branch lists) a failed renewal just means
going on without the token; `github_account` and `github_list_repos` return
the error.

## Progress and events

`Hangar::new` takes one `Arc<dyn EventSink>`; any `Fn(Event) + Send + Sync`
closure is one, and `NoEvents` drops everything. It is called on whatever
thread the work runs on (the blocking pool, the update checker's own thread,
a runtime worker), never the UI thread, so forward each event to the UI's
event loop.

| `Event` | When |
| --- | --- |
| `JobProgress(JobEvent)` | during `clone_repo` / `import_project`, at most every 120 ms; `JobEvent` is `{ job_id, progress: { stage, current, total, bytes, detail } }` |
| `UpdateAvailable(UpdateInfo)` | the hourly checker finds a new version (once per version), or `check_for_update` finds one |
| `UpdateProgress { done, total }` | while `install_update` downloads the installer |
| `UpdateInstalling` | the download is done and the installer runs |

`stage` is `"receiving"` or `"resolving"` for a clone (`current` / `total`
objects or deltas, `bytes` received, `detail` names the submodule while one
clones) and `"copying"` for an import (`current` / `total` files, `bytes`
copied). Events carry the `job_id` the caller passed in; the UI keeps several
jobs apart by it.

### Jobs (clone and import)

- Pick a unique `job_id` per run (the React UI uses `crypto.randomUUID()`).
- `cancel_job(job_id)` sets the job's cancel flag; the job stops at its next
  step, deletes the half-cloned or half-copied folder and returns the error
  "Cancelled.".
- `busy()` is true while any clone or import runs; `install_update` refuses
  to start then. The React UI also warns before a window closes while jobs
  run (`src/jobs.ts`); the Slint app should do the same.

### Updates

- `update_status()` reports the running version, this build's notes and date
  (set at compile time from `HANGAR_RELEASE_NOTES` / `HANGAR_RELEASE_DATE`),
  whether this is an installed copy (release build with `uninstall.exe` next
  to the exe) and any newer release found.
- `watch_for_updates(rt)` starts the hourly checker on a thread of its own
  (installed builds only); `check_for_update_soon()` wakes it (the Tauri app
  calls it when Hangar is started a second time).
- A newer release is offered only if it could be installed: its `latest.json`
  has the update key's signature and its installer is under this repository's
  releases. Otherwise `check_for_update` fails with the reason (the hourly
  check logs it once) and nothing is downloaded.
- `install_update` runs the installer only after checking that the download
  is the size `latest.json` gave and that one of the keys in `update-key.pub`
  (built in) signed it as that version; a download that fails is deleted and
  the call returns the reason. `packaging/README.md` ("Signed updates") has
  the format and the key's handling. A test build can name its own feed and
  key at compile time: `HANGAR_LATEST_RELEASE_URL`, `HANGAR_UPDATE_PUBLIC_KEY`.
- `install_update(showing)` downloads, remembers `showing()` (the workspace
  the asking window shows, asked once the download is done) as the one to
  reopen, and runs the installer. `Ok(ExitForUpdate)` means **exit the
  process now** (Tauri: `cleanup_before_exit()` then `std::process::exit(0)`),
  without letting window-close handlers overwrite the remembered workspace.
  The installer is then running (or done) and the new version starts once
  this process is gone. `Err` means nothing changed.

## Errors

Every fallible call returns `AppResult<T>` = `Result<T, AppError>`.
`AppError`'s `Display` is the human-readable text the UI shows as is (the
Tauri app sends exactly this string to JS; `AppError` serializes as it).

## Files and stored data

`Paths` says where Hangar keeps its own data:

| | `Paths::standard()` |
| --- | --- |
| settings | `%APPDATA%\io.hangar.desktop\settings.json` (`{ version, workspaces, lastWorkspace, githubClientId }`) |
| git config | `%APPDATA%\io.hangar.desktop\git\config` |
| GitHub token | credential store, service `io.hangar.desktop`, account `github-token` |
| log | `%APPDATA%\io.hangar.desktop\hangar.log` (and `hangar.log.old`, `crash-report.txt`) |

A file of Hangar's own that can't be read is never saved over
(`meta::read_stored`): only "not there" means empty. One that is in use or
out of reach makes the change fail (settings) or be skipped (the workspace
index), and one that isn't what Hangar writes is first moved aside as
`<name>.json.bad`. For the settings the user is told (`logfile::tell`, which
the UI shows once: `logfile::take_told`).

The log (`logfile`) is for what goes wrong where nobody is looking: a release
build has no console, and a panic ends it at once. `logfile::init` installs a
panic hook that writes the message, the place and the version; `logfile::note`
adds a line for a failure that has no window to show it in (the jump list, the
hourly update check); `logfile::take_crash` returns the last panic's entry
once, so the next start can say so; `logfile::open` opens the file in the
program Windows uses for `.log` files. The file starts over at 256 KB, keeping
the old one. A crash outside Rust (inside libgit2) or a stack overflow doesn't
run the hook and leaves nothing.

`Paths::standard()` equals the Tauri app's `app_config_dir()`
(`dirs::config_dir()` + identifier, same `dirs` crate), so the installed Tauri
version's files are found. The app builds it with
`Paths::for_identifier(identifier)` (`HANGAR_IDENTIFIER` picks a test identity).

Inside each workspace (all handled by the `workspace` and `meta` modules):
`.hangar/workspace.json` (name, categories), `.hangar/index.json`, the section
folders `Projects`, `Reference`, `.archive`, and per project
`.hangar/project.json` (kept out of git through `.git/info/exclude`).

### A newer and an older Hangar on the same files

Someone can go back to an older Hangar, or run an old standalone exe, on files
a newer one has saved. Three rules keep that safe (`meta.rs`):

- **Every stored file has a format number**, its `version` (`settings.json`,
  `workspace.json`, `index.json`, `project.json`; all are 1, and a file
  without the field is 1). Each struct's `VERSION` is the format it writes and
  the latest it reads.
- **A new field is not a new format.** Every stored struct, at every level,
  keeps the fields it doesn't know (`unknown`, a flattened map) and writes
  them back. So add fields freely, as optional ones with a default, and an
  older Hangar carries them through its own saves.
- **A change an older Hangar would misread gets the next number**: a field
  that changes meaning or type, or one that must not be ignored. A Hangar
  that finds a higher number than it knows leaves that file as it is
  (`meta::parse`, `Stored::Newer`) and says why (`meta::newer_format`): the
  settings fall back to the defaults and refuse changes, a workspace doesn't
  open, the index goes unread and unwritten, and a project shows as a folder
  Hangar has nothing on, which can't be adopted, renamed or moved until
  Hangar is updated.

When raising a `VERSION`, the newer Hangar must still read the older format
and convert it; nothing does that yet because nothing has changed format.

A clone or an import is built in its section folder under the name
`.hangar-incoming-<job id>` and renamed to the project's folder when it is
whole (`workspace::place_incoming`), so a project folder is never half there.
What a job left when Hangar was cut off is never listed as a project and is
removed by the next `scan_projects` (`workspace::clear_incoming`).

### Testing without touching the real app

The user's real workspace, settings and GitHub sign-in must stay untouched
while you develop. Use a throwaway workspace folder, and a different
identifier, so settings and the sign-in are separate:

```rust
let paths = Paths::for_identifier("io.hangar.desktop.slint-test");
// or Paths::new(scratch_dir, "io.hangar.desktop.slint-test")
```

Debug builds also use their own jump-list app ID (`io.hangar.desktop.dev`) and
never update themselves. Never call the updater's `install_update` from a test.

## API by area

`Hangar` methods (the `**Blocks**` / async kind is in the table above):

- **Settings**: `get_settings`, `set_github_client_id`, `forget_workspace`,
  `set_last_workspace` (call when the last window closes, with what it showed),
  `list_workspaces`.
- **Environment**: `environment` (git engine, credential store, VS Code,
  terminal; `ready` is false if a required tool is missing), `app_icons`
  (VS Code's logo as a data URL).
- **Updates**: `update_status`, `check_for_update`, `watch_for_updates`,
  `check_for_update_soon`, `install_update`.
- **Workspace**: `inspect_folder`, `init_workspace`, `open_workspace` (both
  add the workspace to settings and make it the one reopened),
  `scan_projects`.
- **Git**: `git_status`, `git_submodules`, `attach_submodules`, `git_fetch`,
  `git_pull` (fast-forward only), `git_full_history`.
- **Branches**: `git_branches`, `git_switch_branch`, `git_checkout_remote`,
  `git_create_branch`, `git_update_branch`, `git_delete_branch`.
- **Categories and names**: `add_category`, `update_category`,
  `delete_category`, `set_project_categories`, `set_project_name`.
- **Moving**: `move_project`, `unarchive_project`, `adopt_project`.
- **New, clone, import**: `suggest_folder_name`, `create_project`,
  `parse_repo`, `clone_repo`, `cancel_job`, `busy`, `inspect_import`,
  `import_project`.
- **GitHub**: `github_account`, `github_start_device`, `github_poll_device`
  (poll every `interval` seconds; `SlowDown` raises it), `github_sign_in_token`
  (personal access token), `github_sign_out`, `github_search`,
  `github_branches`, `github_list_repos`. The device-code sign-in goes through
  Hangar's own OAuth App (`github::CLIENT_ID`; it has no client secret, and the
  device flow needs none) unless the settings have the client ID of the user's
  own (`set_github_client_id`; empty goes back to Hangar's).
- **Other apps**: `open_in_explorer`, `open_in_vscode`, `open_in_terminal`,
  `open_url` (https only, default browser).

Free functions and types outside `Hangar`:

- `launch`: `parse(args) -> Launch`, `Intent` (`{ workspace, startScreen }`,
  what `launch_intent` returns), `Windows` (per-window intent, the workspace
  each window shows, the last focused window: `next_label`, `set_intent`,
  `intent`, `set_showing`, `showing_in`, `window_showing`, `focused`,
  `last_focused`, `closed`), `window_title(name)` ("<name> — Hangar"),
  `quote_arg`.
- `jumplist`: `init_process`, `tag_window(hwnd)`, `repair_shortcuts`,
  `refresh(workspaces)` (in the background; `settings::save` calls it too),
  `APP_ID`.
- `updates`: `finish_update`, `installed`, `Updater`.
- `settings::same_path` (Windows path comparison), `naming`, `meta`,
  `workspace`, `git`, `branches`, `github`, `importer`, `system`: the
  underlying operations, sync and blocking unless `async`.

## What stays with the UI

Not in this crate, because it belongs to the window toolkit:

- the single-instance handoff (`app/src/instance.rs`, the protocol of the
  Tauri app's `tauri-plugin-single-instance`). On a second launch: `check_for_update_soon()`, then `launch::parse` its
  arguments and focus `Windows::window_showing` / `last_focused` or open a
  window with that intent;
- folder pickers (`app/src/platform.rs`);
- the frameless window (`app/src/frame.rs`), its title
  (`launch::window_title`), showing it after the first frame.
