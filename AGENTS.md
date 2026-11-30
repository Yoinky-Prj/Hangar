# Hangar: notes for agents

Hangar is a Windows app (10 and 11, 64-bit) that keeps code projects in one workspace folder
and shows each one's Git status. Rust throughout: a Slint UI (`app/`) over a backend library
(`crates/hangar-core`) with libgit2 built in. No Node, no WebView, no system Git.

## Where things are

| For | Read |
| --- | --- |
| What the app does, for users; building from source | `README.md` |
| The app: crate layout, which area owns which files, the `App` global and `Ctx`, the widget kit, theme, motion rules, gotchas | `app/README.md` |
| The backend: every `Hangar` method, which calls block, events, updates, where data is stored | `crates/hangar-core/README.md` |
| The installer, the release files, `latest.json`, what the app must keep for updates to work | `packaging/README.md` |

```
app/                     package hangar (a Cargo workspace with app/ui)
  src/lib.rs             the app: run() is startup; Extensions are its optional parts (none yet)
  src/main.rs            hangar.exe: calls hangar::run
  src/areas/<area>/      workspace, add_project, settings, start: one install(ctx) each
  src/shell/             Ctx (per window), routing, toasts, floating layers
  src/bridge.rs          backend calls off the UI thread, results back on it
  src/convert.rs         hangar-core structs -> Slint structs
  ui/                    package hangar-ui: the .slint files (areas/, kit/, shell/, theme.slint)
crates/hangar-core/src/  git.rs, branches.rs, github.rs, workspace.rs, updates.rs, settings.rs ...
packaging/               installer.nsi, build-release.ps1, test/
.github/workflows/build.yml   builds and tests every push to main and every pull request
```

The READMEs cite "shared notes" (`build-speed.md`, `p1-*.md`, `phase2-integration.md`,
`runtime-memory.md`, `motion-polish.md`). Those files are not in this repository.

## Building and testing

```powershell
cd app
cargo run                              # debug build, with its own settings and sign-in
cargo run --features live-preview      # UI work: .slint edits reload in the running window
cargo run -- --gallery                 # every widget in every state (debug builds)
cargo check                            # Rust errors only, about a second
cargo build --release                  # target\release\hangar.exe: what ships, about 3 minutes
cargo test                             # the app's tests
cd ..\crates\hangar-core; cargo test   # the backend's tests
```

- Build the app from `app/`: `app/.cargo/config.toml` sets the stack rustc needs for the
  generated UI code and links the C runtime into the exe (so it needs no
  `vcruntime140.dll` on the PC), and Cargo reads it from where the build starts.
- A debug build has its own identity (`io.hangar.desktop.slint-dev`). **A release build is
  Hangar itself**: the installed copy's settings, GitHub sign-in and single-instance lock. Set
  `$env:HANGAR_IDENTIFIER = "io.hangar.desktop.test"` before running one.
- Use a throwaway workspace folder. The user's real workspace, settings and sign-in stay
  untouched.
- Never renew, print or overwrite the real GitHub sign-in from test code. Its refresh token
  works once: a test that renews it signs the installed app out.
- Never call `install_update` from a test.
- `cargo test -- --ignored` in hangar-core adds three tests that reach GitHub (read-only,
  unauthenticated).
- Commands run from the Claude desktop app's bash tool write to a private copy of the registry
  and AppData. Run the app and the installer tests from PowerShell.
- A `.slint` mistake can make rustc take all the machine's memory (below). When unsure, build
  with `pwsh tools/capped.ps1 cargo build`, which stops at a memory cap.

## Rules for changes

- **Backend calls never run on the UI thread.** Network and git calls go through `ctx.bridge`
  (`run`, `blocking`, `background`); the table in `crates/hangar-core/README.md` says which
  kind each method is.
- **Keep the area split.** Area code stays in its area's folders (`ui/areas/<area>/`,
  `src/areas/<area>/`); areas reach each other only through the `App` global and `Ctx`.
- **hangar-core knows nothing about the UI.** It has no Slint dependency; converting its
  types for the UI is `app/src/convert.rs`.
- **Installed copies must keep working.** They update themselves with the code they already
  have, so these don't change without a migration: the exe name `hangar.exe`, the identifier
  `io.hangar.desktop`, the settings and workspace file formats, the release file names, the
  fields of `latest.json`, the update key (`crates/hangar-core/update-key.pub`:
  add a key, never swap it) and what its signature covers, the installer's
  switches and registry values (`packaging/README.md`, "What the Slint app must
  keep").
- **Don't bump the version.** `version` in `app/Cargo.toml` is not the released version: a
  release's build writes its tag there.
- **A push must build and pass the tests.** `.github/workflows/build.yml` builds the release
  exe and runs both crates' tests on every push to main and every pull request. Run the tests
  before committing, and `cargo build --release` when a change could break only that build
  (the gallery and the debug-only switches aren't in it).
- **What goes wrong unseen goes to the log.** A release build has no console: report a
  failure the user can act on with a toast, and one that has no window to show it in with
  `hangar_core::logfile::note`. Panics are written there by themselves
  (`<config>\hangar.log`), and the next start says so.
- **Two lock files.** `crates/hangar-core/Cargo.lock` stays in step with `app/Cargo.lock`: no
  package in both at different versions.
- **Generated files are generated.** `ui/icons/**` and `ui/kit/icons.slint` come from
  `app/tools/gen-icons.tsx` (`cd app/tools; bun install; bun gen-icons.tsx`); add an icon
  there, not by hand.

## Slint: what goes wrong most

`app/README.md` ("Theme", "Widget kit", "Gotchas") has the full list. The ones that cost most:

- **Nested function calls in `.slint` grow the generated Rust exponentially** (`f(g(h(x)))`
  with `x` used several times). Pass intermediate results through `let`. `ui/build.rs` stops
  at 40 MB of generated code.
- **A `for` builds every row, visible or not.** A list that can reach hundreds of rows builds
  only the ones near the view (Add project's `RepoList` shows how).
- **Long text never sets a minimum width**: it elides, or wraps with `min-width: 0`.
  Otherwise the minimum climbs up to the window.
- **Hover appears at once and fades out**; nothing fades in on hover.
- **Anything that moves with text in it moves in whole pixels** (`Px.snap(v, 1phx)`).
- **A closing dialog, menu or popover is only a picture**: guard its callbacks and `changed`
  handlers with `!closing`, and open or close it through `layers::show` / `open_modal` /
  `close`.
- **Focus can vanish** when the focused element is destroyed; give it back to the window or
  dialog.
- **Use `Theme.medium` where the design says weight 500.**
- Every interactive kit widget has a `preview` property that forces a state, and the gallery
  shows it in each one, light and dark. Do the same for a new widget.

## Conventions

- A commit message is one line that says what changes for the app or its user ("Cloning an
  empty repository lands on main instead of master"), without a type prefix.
- Comments say why, not what. Many name the React or Tauri file a piece was ported from;
  those files are in the git history (`app/README.md` shows how to read one).
