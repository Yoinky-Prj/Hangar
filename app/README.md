# Hangar (Slint)

Hangar's app: package `hangar`, binary `hangar.exe`, a Slint UI over the backend in
`crates/hangar-core`, called directly. It replaced the React + WebView2 UI (`src/`) and the
Tauri shell (`src-tauri/`), which were removed at the cut-over (phase 2b). Built in phases:
the foundation (theme, widget kit, window shell, backend bridge), four areas ported in parallel
(workspace, add-project, settings, start), then integration (phase 2a: second-launch handoff,
several windows, packaging hooks, parity pass).

**Where the code came from.** Comments name the React and Tauri sources each piece was ported
from (`AddProjectDialog.tsx`, `workspace.css`, `src/api.ts`, `src/styles/tokens.css`,
`src-tauri/src/launch.rs`, ...). Those files are in the git history: the last commit that has
them is the parent of the cut-over commit, so
`git show "$(git log -1 --format=%H --diff-filter=D -- src/App.tsx)^:src/components/AddProjectDialog.tsx"`
shows one (components are in `src/components/`, styles in `src/styles/`).

```powershell
cd app
cargo run                                # debug build: its own settings (io.hangar.desktop.slint-dev)
cargo run -- --gallery                   # every widget in every state, light and dark (debug builds)
cargo run --features live-preview        # UI work: .slint edits reload in the running window
cargo run --profile fast-release         # optimized, without LTO: quick to rebuild, not for measuring
$env:HANGAR_IDENTIFIER = "io.hangar.desktop.test"; cargo run --release   # release, test identity
```

How long each kind of edit takes to rebuild, and the other build switches: "Building" below.

- **Release builds use the real identity** (`io.hangar.desktop`: the installed Hangar's
  settings, GitHub sign-in, single-instance lock, taskbar ID and jump list) unless
  `HANGAR_IDENTIFIER` names another; test with a test identifier. Only the real identifier
  rewrites the jump list (hangar-core `Paths::is_standard`).
- One process: a second `hangar.exe` hands its arguments to the running copy and exits (the
  same protocol as `tauri-plugin-single-instance`, so the Tauri and Slint builds recognise
  each other under one identifier: with the installed Hangar running, a Slint release build on
  the real identifier just brings Hangar forward).
- `--gallery=light` / `--gallery=dark` opens one gallery window; its header switches the theme
  (System / Light / Dark) and Reduce motion. Release builds leave the gallery out (build with
  `HANGAR_GALLERY=1` to keep it).
- `--theme light|dark` (or `HANGAR_THEME`) pins the app's colours; by default they follow
  Windows' app mode, live.
- `HANGAR_RENDERER=femtovg` uses the OpenGL renderer in a build with `--features opengl`; the
  shipped exe has the software renderer only (it keeps the UI attached to the window while
  resizing).
- Commands run from Claude's bash tool run inside the Claude app's MSIX container: their
  writes to HKCU and AppData go to a private copy. Run the app from pwsh to see real effects.

## Building

The first build takes 2-3 minutes (libgit2, reqwest, Slint; debug builds optimize their
dependencies too, so a debug window renders at near release speed). After that, what an edit
costs (Ryzen 7 9800X3D, 16 threads; `measure/build-speed.ps1` measures it, `build-speed.md` in
the shared notes has every number):

| Edit | Build | Rebuild | Peak memory |
| --- | --- | --- | --- |
| Rust (`src/`, hangar-core) | `cargo run` | ~2.5 s | 1.5 GB |
| Rust, errors only | `cargo check` | ~1 s | 0.7 GB |
| .slint | `cargo run --features live-preview` | none: the window reloads | |
| .slint | `cargo run` | ~17 s (~13 s with `HANGAR_GALLERY=0`) | 3.8 GB |
| Rust, optimized | `cargo run --profile fast-release` | ~6 s | 1.2 GB |
| Rust, what ships | `cargo build --release` | ~3 min (fat LTO, one thread) | 2 GB |

- **The UI is its own crate** (`ui/`, hangar-ui): Slint turns the .slint files into ~26 MB of
  Rust (31 MB with the gallery), which only a .slint edit recompiles. Converting between
  hangar-core's types and the UI's stays in the app (`src/convert.rs`, plain functions).
- **Live preview** (`--features live-preview`, debug builds): the UI crate is a small wrapper
  that compiles the .slint files when the app starts and again whenever one is saved, and the
  window swaps in the new UI; the app's Rust keeps working (callbacks, properties, the
  driver). For laying out and styling, never for measuring: the window opens ~0.5 s later,
  draws ~1.7x slower than a debug build (a resize frame 9.6 ms against 5.7) and takes ~140 MB
  (the Slint compiler and interpreter run inside it). After a reload the window can come back
  a little smaller.
- **`fast-release`**: release without LTO, 16 codegen units. A resize frame is ~5-25 % slower
  than `--release` and the exe 0.9 MB bigger; measure frame times with `--release`.
- **Debug info**: dev builds have line tables only (panics and backtraces keep file:line) and
  none for the generated UI; for a debugger that shows variables, build with
  `$env:CARGO_PROFILE_DEV_DEBUG = "true"`.
- **The gallery** is in every debug build; `$env:HANGAR_GALLERY = "0"` leaves it out
  (16 % less generated code). Cargo rebuilds the UI crate whenever `HANGAR_GALLERY` changes.
- **Memory**: a clean build peaks at ~6-7 GB over all its parallel jobs, ~4 GB of it in the
  rustc that compiles the generated UI. `pwsh tools/capped.ps1 cargo build --release` runs a
  build in a job object capped at 24 GB (`-LimitGB`): a runaway rustc (see Gotchas, nested
  function calls) fails at the cap instead of taking the machine. It also prints the build's
  time and peak.
- **sccache** (optional, not set up by the repo): it caches compiled dependencies across
  worktrees. With a warm cache a clean debug build took 124 s in another folder and 82 s in
  the same one, against 157 s without; one with an empty cache ~10-20 s longer. Install it
  (`cargo install sccache --locked --no-default-features`: the local disk cache only, ~1.5
  min), then `$env:RUSTC_WRAPPER = "sccache"` for a session, or set it as a user environment
  variable for every build. Changing `RUSTC_WRAPPER` rebuilds everything once. The
  workspace's own crates are incremental, which sccache doesn't cache.
- **Windows Defender** scans every file a build writes; an exclusion for the repository,
  `%USERPROFILE%\.cargo` and `%USERPROFILE%\.rustup`, or a Dev Drive for the repository,
  speeds builds up at the cost of not scanning those files (admin; not measured here, see
  `build-speed.md`).

## Crate layout

```
app/
  Cargo.toml, build.rs      the app (package hangar; the workspace root), the exe icon
  vendor/                   Slint's software renderer with Chrome's text gamma (HANGAR-PATCH.md)
  .cargo/config.toml        RUST_MIN_STACK for rustc (Slint's generated code is deep); the C runtime linked into the exe
  assets/                   app icons (app-icon.svg is the source), hangar.rc
  tools/gen-icons.tsx       generates ui/icons/** and ui/kit/icons.slint from lucide-react
                            (tools/ is its own small bun package: package.json, bun.lock)
  tools/brand-icons.ps1     renders ui/shell/brand/ (the chrome's app icon, one bitmap per scale)
  tools/capped.ps1          runs a build with a memory cap (a job object) and reports its peak
  measure/                  resize / memory / build-speed measuring scripts, shot.ps1
  ui/                       the hangar-ui crate: the .slint files and the Rust generated from them
    Cargo.toml, build.rs    slint-build of main.slint (+ a size guard); lib.rs includes the result,
                            which the app imports as `ui` (`ui::AppWindow`, `ui::ProjectEntry`...)
    main.slint              AppWindow: routes, floating layers, shortcuts, exports for Rust
    with-gallery.slint      debug builds' root: main.slint plus the gallery
    theme.slint             Theme (every token of tokens.css), Ease, Mix, Tone
    api/types.slint         the src/api.ts types as Slint structs (shared)
    kit/                    the widget kit (kit.slint re-exports everything)
    icons/                  generated SVGs: lucide/, frames/ (rotation frames), custom/
    shell/                  App + Caption globals, window chrome
    areas/<area>/           one folder per phase-1 area (api.slint = its interface)
    gallery/gallery.slint   GalleryWindow (--gallery)
  src/
    lib.rs                  the app: `run` is startup (hangar-core's order), --gallery, renderer,
                            identifier; `Extensions` are its optional parts (none yet)
    main.rs                 hangar.exe: calls `hangar::run`
    instance.rs             single instance: the lock and the second-launch handoff
    windows.rs              the process's windows ("main", "w1"...), what a second launch opens
    legacy.rs               cleans up after the Tauri version (its WebView2 profile)
    drive.rs                debug builds (or --features drive): HANGAR_DRIVE, scripted input, snapshots
    convert.rs              hangar-core structs -> Slint structs; util.ts helpers
    bridge.rs               worker threads / tokio -> results on the UI thread; events
    jobs.rs                 jobs.ts: running jobs for the close guard
    theme.rs                Windows app mode + "Animation effects", live
    platform.rs             HWND, window messages, clipboard, folder picker
    frame.rs                frameless window, per HWND (caption hit-testing, tao's insets)
    shell/                  Ctx (per window), boot / routing, toasts, overlay input hook,
                            layers.rs (the floating layers' instances: closing animations)
    areas/<area>            one Rust module per phase-1 area, entry point `install(ctx)`
    gallery.rs              opens the gallery windows
```

## Ownership

Phase 1 ran one session per area, each in its own files; the table is still the map of who
owns what. Since the integration the foundation isn't frozen any more, but keep the split:
area code in the area folders, cross-area calls through `App` / `Ctx`.

| Area | UI | Rust | Replaces |
| --- | --- | --- | --- |
| **workspace** | `ui/areas/workspace/**` | `src/areas/workspace/**` | WorkspaceScreen, Sidebar, ProjectList, DetailPanel (+ SubmoduleDetail, Summary), Branches, Launchers |
| **add-project** | `ui/areas/add-project/**` | `src/areas/add_project/**` | AddProjectDialog |
| **settings** | `ui/areas/settings/**` | `src/areas/settings/**` | SettingsDialog (its About tab is the start area's `AboutTab`) |
| **start** | `ui/areas/start/**` | `src/areas/start/**` | StartScreens, WorkspaceSwitcher, WorkspaceSetup, Update.tsx (button, dialog, AboutTab, notes), CloseGuard |
| foundation | `ui/main.slint`, `theme.slint`, `kit/**`, `icons/**`, `api/**`, `shell/**`, `gallery/**` | `lib.rs`, `main.rs`, `instance.rs`, `windows.rs`, `ui/lib.rs`, `ui/build.rs`, `convert.rs`, `bridge.rs`, `jobs.rs`, `theme.rs`, `platform.rs`, `frame.rs`, `legacy.rs`, `drive.rs`, `shell/**`, `gallery.rs`, `build.rs` | App.tsx, common.tsx, Tooltips.tsx, TitleBar.tsx, Brand.tsx, the styles, src-tauri's shell |

- A new global: declare it in the area's `api.slint` and add it to that area's export line in
  `ui/main.slint`. Structs and enums need no export.
- Cross-area calls go through the `App` global (below); the only cross-area imports are the
  start area's `UpdateButton` and `WorkspaceSwitcherButton` (title bars) and its `AboutTab`
  (Settings).
- `Cargo.lock` was seeded from `crates/hangar-core/Cargo.lock`; keep hangar-core's packages at
  those versions.
- Build times and memory are in "Building" above. `ui/build.rs` refuses to go on if the
  generated Rust passes 40 MB (see Gotchas).

## Shared state and cross-area calls: the `App` global (`ui/shell/app.slint`)

Read anywhere in .slint: `App.route`, `App.env`, `App.settings`, `App.ws` (the open
workspace), `App.projects` (its projects, kept by the workspace area), `App.account-state`,
`App.account`, `App.account-error`, `App.update-loaded` + `App.update` (Update.tsx's store),
`App.icons`, `App.jobs` (jobs.ts), `App.version`, `App.win-maximized`, `App.win-active`,
`App.toasts`.

| Callback | What | Implemented by |
| --- | --- | --- |
| `toast(kind, text)`, `dismiss-toast(id)` | useToast(): ok / info 4.5 s, errors 10 s, at most 5 | shell |
| `copy-text(text)`, `open-url(url)` | clipboard, default browser | shell |
| `minimize()`, `toggle-maximize()`, `close-window()` | window controls (close asks the close guard while jobs run) | shell |
| `show-workspace(view)` | a workspace was opened or created: route to it | shell |
| `leave-workspace()` | back to the start screen | shell |
| `retry-boot()` | EnvBlocker "Check again" | shell |
| `open-add-project(tab)` | "github" / "url" / "new" / "import" | add-project |
| `open-settings(tab)` | "github" / "categories" / "environment" / "workspace" / "about" | settings |
| `open-setup(path, entry-count)` | WorkspaceSetupDialog | start |
| `open-update-dialog()` | UpdateDialog | start |

The same state on the Rust side is `Ctx` (`src/shell/mod.rs`), handed to every area's
`install(ctx)`: `ctx.workspace()`, `ctx.projects()` / `set_projects`, `ctx.settings()` /
`set_settings`, `ctx.env()`, `ctx.account()` / `set_account`, `ctx.set_workspace_config`,
`ctx.toast(kind, text)` / `toast_error(e)`, `ctx.open_workspace(path)`,
`ctx.show_workspace(view)`, `ctx.leave_workspace()`, `ctx.on_workspace_change(f)` (open, switch
and leave), `ctx.request_close()`, `ctx.quit()`, `ctx.jobs`, `ctx.bridge`, `ctx.hangar()`.

## Areas and their interfaces

An area's interface is its `ui/areas/<area>/api.slint`: one global per React component (or
group), whose properties are that component's props and state and whose callbacks are its
handlers; comments name the React prop each member stands for. Each Rust module has one entry
point, `install(ctx)`, called once per window. The area notes in the shared notes folder
(`p1-*.md`) list what each port verified and its known differences.

| Area | Globals | Components |
| --- | --- | --- |
| workspace | `WorkspaceApi`, `BranchesApi` | `WorkspaceScreen` (top bar, sidebar, list, detail panels, context menu) |
| add-project | `AddProjectApi` | `AddProjectDialog` (four tabs, footer with JobBar / Cancel) |
| settings | `SettingsApi` | `SettingsDialog` (GitHub, Categories, Environment, Workspace, About) |
| start | `PickerApi`, `SwitcherApi`, `SetupApi`, `UpdateApi`, `AboutApi`, `CloseGuardApi`, `StartUtil` | `Splash`, `StartError`, `EnvBlocker`, `WorkspacePicker`, switcher button + popover, `WorkspaceSetupDialog`, `UpdateButton` + `UpdateDialog`, `AboutTab`, `CloseGuardDialog` |

Shared API types are in `ui/api/types.slint` (`ProjectEntry`, `GitStatus`, `SubmoduleInfo`,
`BranchList`, `Account`, `GhRepo`, `WorkspaceSummary`, `JobProgress`, ...), filled from
hangar-core's structs by `src/convert.rs`. Slint has no null: see the mapping at the top of
that file. `ProjectEntry` carries `title`, `title-owner`, `title-name` and `subtitle`
precomputed.

Debug-only switches (release builds ignore them): `HANGAR_DRIVE=<folder>` (src/drive.rs:
clicks, keys, `snap` / `snapat`, `at MS LINE`, `heap` (the process heap's allocated / committed
bytes), `panic` (a panic on the UI thread, to see what the log file keeps), per window; also in a release build made with `--features drive`, for measuring without
desktop input), `HANGAR_FAKE_GITHUB=1` (add-project's signed-in state without GitHub; also in
`--features drive` builds, with `HANGAR_FAKE_GITHUB_REPOS=<n>` more repos and
`HANGAR_FAKE_AVATAR=<url>`) and `HANGAR_PICK_FOLDER=<path>` (add-project), `HANGAR_SETTINGS=<tab>[,state...]` (settings/preview.rs), `HANGAR_TEST_*`
(start/testing.rs), `HANGAR_TEST_STATUS_DELAY=<ms>` (workspace: slows each git status read,
to see the loading states), `HANGAR_FRAMELOG=<file>` (src/framelog.rs: every pointer move and
every rendered frame with its render time; also in a release build made with `--features
framelog`). `SLINT_SCALE_FACTOR=1.5` (Slint's own) renders at another display scale.

## Backend bridge (`src/bridge.rs`, `src/jobs.rs`)

hangar-core (its README) has async calls (network), blocking calls (git, scans, moves) and
quick ones. The first two never run on the UI thread:

```rust
let c = Rc::downgrade(ctx);
ctx.bridge.blocking(move |h| h.git_status(&path), move |res| {   // tokio's blocking pool
    let Some(ctx) = c.upgrade() else { return };                 // back on the UI thread
    match res { Ok(s) => { /* convert::git_status(&s) */ } Err(e) => ctx.toast_error(e) }
});
ctx.bridge.run(move |h| async move { h.git_fetch(&path).await }, move |res| { /* UI thread */ });
ctx.bridge.background(move || some_blocking_io(), move |v| { /* UI thread */ });
let id = ctx.bridge.on_event(move |e| if let hangar_core::Event::JobProgress(p) = e { /* p.job_id */ });
```

Completion closures run on the UI thread (via `slint::invoke_from_event_loop`) and needn't be
`Send`. Backend events (clone / import progress, update news) are re-dispatched on the UI
thread to every `on_event` listener; filter by your job id (`bridge::new_job_id()`). Long work
registers a job so closing asks first (jobs.ts):
`let job = ctx.jobs.start("Cloning owner/repo", Some(Box::new(move || h.cancel_job(&id))));`
ends when `job` is dropped; `App.jobs` mirrors the list. `ctx.jobs.when_idle(timeout, f)`
and `cancel_all()` back the close guard.

## Theme (`ui/theme.slint`)

`Theme` has every custom property of `src/styles/tokens.css` under its CSS name
(`--bg-app` is `Theme.bg-app`), light and dark; `Theme.dark` switches them and follows
Windows' app mode live (src/theme.rs watches WM_SETTINGCHANGE), as `prefers-color-scheme`
does. Surfaces, the legacy aliases, borders, ink, accent, status colours (`-soft`,
`-border`), section colours, scrollbar / tooltip / backdrop colours, radii `r-xs`..`r-xl`,
`r-pill`, `radius`.

- Shadows `shadow-xs`..`shadow-lg` are `Elevation { a, b }` (two `ShadowLayer { y, blur,
  color }`); draw them with the kit's `Shadow`.
- Fonts `font-sans` (Segoe UI Variable Text), `font-display` (Segoe UI Variable Display),
  `mono` (Cascadia Mono). **Use `Theme.medium` where the CSS says `font-weight: 500`**:
  WebView2 draws Segoe UI Variable's Semibold for 500, Slint would interpolate a lighter true
  500 (300, 400, 600, 700 match as is). `lh-140/145/150` are CSS line-heights as Slint
  `line-height-factor` (Segoe UI's natural line is 1.34 em); the factor only spaces lines, so
  pad wrapped text by `half-leading-*` x font size to match CSS heights (Callout and Toast do).
- Motion: `dur-fast` (110 ms), `dur-med` (180 ms) and the literal durations the CSS uses
  (`d80`..`d170`), all 0 with `Theme.reduce-motion` (Windows "Animation effects" off, live),
  plus `Theme.motion`. Easings are in the `Ease` global (`Ease.out` = `--ease-out`,
  `Ease.spring` = `--ease-spring`; easing properties can't be exposed to Rust). The
  transitions React didn't have (below) use `slide` (160 ms), `slide-quick` (90), `slide-fade`
  (90), `fade-in` (140), `screen-fade` (180), `reflow` (160) and `scroll` (180), also 0 with
  reduce motion; what travels uses `Ease.glide` / `Ease.scroll` (easeOutQuad: full speed from
  the first frame, then slowing), what appears `Ease.out`.
- **Hover appears at once and fades out** (`animate background { duration: hovered ? 0ms :
  Theme.dur-fast; }`), unlike the CSS, which faded both ways: a hover then keeps up with a
  pointer sweeping across items, and the 2 px gap between list rows doesn't dim both. Do the
  same for anything new with a hover state.
- **Long text never sets a minimum width.** In Slint 1.19 a Text's minimum width is its whole
  width when it doesn't wrap (and clips), its longest word when it word-wraps, one "…" when it
  elides, and 0 when it char-wraps; in a layout that minimum climbs up to the card, the panel and
  the window. So text that shows data either elides (`overflow: elide`, where React has
  `text-overflow: ellipsis`) or wraps with `min-width: 0` (word-wrap then breaks a word that
  doesn't fit anywhere, as CSS's `overflow-wrap: anywhere` does). A row of one-line pieces in a
  FlexboxLayout (KvWord) can't break a word: lay the value out as wrapping text when its longest
  word is wider than the column (`LastCommitValue`, the Upstream row). A GridLayout column takes
  its cells' minimum width (a one-column VerticalLayout doesn't), so the inspector's pages set
  `min-width: 0` in their shared cell.
- `color-mix()` results are precomputed and named after their rule (`btn-hover-border`,
  `accent-solid-border`, `selection`, `segmented-on-bg`, `modal-foot-bg`, `logo-top`, ...).
  `Mix.srgb(a, b, p)` is `color-mix(in srgb, a p, b)` with premultiplied alpha.
  `Tone.fg/soft/border(tone)` map a tone name to its colours.

## Widget kit (`ui/kit/`; import from `kit/kit.slint`)

| Widget | React / CSS | Main properties |
| --- | --- | --- |
| `Icon` | lucide `<X size color>` | `source: Icons.<kebab-name>`, `size`, `tint` (transparent = full colour), `tint-duration` |
| `Spinner` | `<LoaderCircle className="spin">` | `size`, `tint`; instantiate only while it spins |
| `TurnIcon` | turning chevrons (`.ws-switch-chev`, the row twisty) | `frames`, `step`, `turned`, `angle` |
| `Button` | `.btn` + `primary` / `ghost` / `danger`, `small` / `lg`, `icon`, `block` | `text`, `icon`, `busy`, `kind: ButtonKind`, `size: ButtonSize`, `icon-only`, `enabled`, `tooltip`, `label`, `clicked`; `.focus()` |
| `ButtonGroup` | `.btn-group` | children `Button { grouped: true; }` (`divider: true` after the first) |
| `LinkBack`, `LinkToggle` | `.link-back`, `.link-toggle` | `text`, `clicked` |
| `TextField` | `.input` | `text`, `placeholder`, `mono`, `input-type`, `enabled`, `read-only`, `edited`, `accepted`, `key-pressed`, `select-all()`, `unfocus()`; `.focus()` |
| `SearchField` | `.search` + `.kbd-hint` + `.search-clear` | `text`, `placeholder`, `kbd`, `in-modal`, `compact` (top bar), `edited`, `escaped` (Esc clears, then leaves) |
| `Field` | `.field` | `label`, children |
| `Checkbox` | `input[type=checkbox]` + `.check` | `checked`, `text`, `enabled`, `toggled` |
| `Segmented` | `.segmented` | `items: [SegmentItem]`, `value`, `changed-to`; each option is a Tab stop (Enter / Space picks it); `preview-hover`, `preview-focus` take an item id |
| `Pill` | `.pill` and its tones | `text`, `tone` ("" / ok / warn / danger / accent / violet / teal / projects / reference / archive), `dot`, `icon`, `mono`, `in-card`, `tooltip` |
| `BranchPill`, `PillLink` | `.branch-pill`, `button.pill-link` | `branch` / `text`, `tooltip`, `clicked` |
| `Dot`, `CategoryChip`, `CategoryToggle` | `.dot`, `span.cat-chip`, `button.cat-chip` | `color`, `name`, `on`, `clicked` |
| `Callout` | `.callout` (+ `warn`, `danger`) | `tone`, `icon`, `text`, children |
| `Card`, `KvRow` | `.card`, `.kv` | `title`, children / `key`, `value`, `mono` |
| `ProgressBar`, `JobBar` | `.progress` (+ `indeterminate`), JobBar | `value` 0..1, negative = indeterminate; `label` |
| `Kbd`, `KbdHint` | `kbd`, `.kbd-hint` | `text` |
| `EmptyState` | `.empty` + `.empty-icon` | `icon`, `text`, children (actions) |
| `PanelCard` | `.panel-card` (start screens) | children, `inset`, `spacing` |
| `ScrollArea` | the 8 px overlay scrollbar | `content-height`, `scroll-y`, `drawn-y` (where the content is drawn while it glides), `inner-width`, `gutter-both`, `reveal(top, h)`, `scroll-to(y)`, `veil-color` + `fade-in()` |
| `Glide`, `Veil` | (none: transitions React didn't have) | a gliding selection indicator, `place(key, x, y, w, h)`, `active`, `duration`; a fade-in cover, `fill`, `cover()` |
| `Toast`, `ToastStack` | `.toast`, `.toasts` | the window has the stack: call `App.toast(kind, text)` |
| `Modal`, `ModalTabs`, `ModalBody`, `ModalFooter` | common.tsx `Modal`, `Tabs`, `.modal-*` | inherit `Modal` (`title`, `dialog-width`, `tall`, `locked`, `close`, `closing`, `handover`) and put the parts inside; tabs `tabs: [TabItem]`, `value`, `disabled`, `locked`; body `flush`, `locked`, `spacing` |
| `ContextMenu` | common.tsx `ContextMenu` | `at-x` / `at-y` (window coordinates), `items: [MenuEntry]`, `closing`, `activated(id)`, `closed`, `escaped` (Escape closed it; before `closed`) |
| `TextMenuLayer`, `TextMenuArea` | (none: Chromium's own menu) | the window has one layer: a right-click in a `TextField` / `SearchField` opens Cut / Copy / Paste / Select all through the `TextMenu` global. For a `TextInput` of your own, put a `TextMenuArea` around or under it: bind `anchor`, `cursor`, `has-text` (`read-only`, `secret`, `active`) and do what `act(action, from, to)` says |
| `Popover` | the `.ws-pop` frame | `at-x` / `at-y`, `panel-width`, `anchor: Rect`, `closing`, `dismissed`, children |
| `TooltipLayer`, `TipTrigger`, `TooltipBox` | Tooltips.tsx (`title=`) | widgets take `tooltip`; add a `TipTrigger` to your own elements |
| `ComboList` | `.combo-list` | `items: [ComboItem]`, `current`, `pick(i)` |
| `Hint`, `Mono`, `Caps`, `Heading` | `.hint`, `.mono`, section caps, dialog h2 | text styles |
| `Shadow`, `Specular`, `FocusOutline`, `FocusRing` | box-shadow layers, inset highlight, `:focus-visible` outline, input ring | building blocks for area widgets |

Every interactive widget has `preview: Preview.none / hover / active / focus` to force a state
(the gallery uses it). Focus rings follow `:focus-visible`: they appear after keyboard input,
not after a click (`FocusState.keyboard`, set in src/shell/overlay.rs). Floating pieces close
on an outside press the way React's document listeners do: src/shell/overlay.rs watches the
press before Slint handles it and still lets it through.

**Closing animations** (not in React, where floating UI unmounts at once): dialogs, the
context menu, popovers, the colour picker and toasts animate out, their entrance played
backwards in 100-140 ms on `Ease.exit` (`Theme.exit-*`, 0 with reduce motion). Each is drawn
from a model of its instances, `[Layer]` in its API global, kept by src/shell/layers.rs:
`for l in SettingsApi.layers: SettingsDialog { closing: l.closing; handover: l.handover; }`.
Open and close a layer through `layers::show` / `open_modal` / `close` next to its `open` flag:
the flag (the state) changes at once, the closing instance lingers only as a picture. A
reopened layer gets a fresh instance (one still animating out goes at once), any press, wheel
or key drops the closing instances first (overlay.rs `before`, so the input lands under them),
and a dialog that opens as another closes takes over its backdrop. A closing instance must not
act: guard callbacks and `changed` handlers with `!closing`. The tooltip fades out on its own
(TooltipLayer), and the combo suggestions close at once (they follow typing).

**Transitions** (not in React, which snapped; kit/motion.slint): selections glide, replaced
content fades in, rows open and close.
- `Glide` is one indicator under a group of items. The selected item reports where it is
  (`init` and `changed` on its on-state and geometry call `glide.place(key, ...)`); a new key
  glides there from wherever the indicator is (quick input retargets, it never queues), the
  same key snaps (the item moved by itself: a reflow, a resize, compact mode). Geometry that
  follows the window (widths) is bound live, never animated. Used by the sidebar, the project
  list (WorkspaceApi `view-listed` / `selected-listed` say when they show), the Settings nav,
  `ModalTabs`' underline and `Segmented`'s pill.
  It never moves faster than 4 px/ms (25 px a frame at 165 Hz): a glide travels at most
  `reach` (duration x 2.17 px/ms: 348 px at 160 ms, 195 px or four list rows at 90 ms). A
  farther jump crosses over instead (`Theme.slide-fade`): the old spot fades out where it is
  and the indicator fades in one item short of the new one and glides the last stretch. Each
  use draws that fading old spot with a copy of the look at `trail-x / -y / -w / -h`, opacity
  `trail-level` (the looks are small components: `RowOnLook`, `SideOnLook`, `NavOnLook`,
  `UnderlineLook`, `PillLook`).
- `Veil` is a rectangle in the background colour over content that was just replaced, clearing
  from opaque (the look of an opacity fade without a layer). `cover()` does nothing while
  changes come faster than `Theme.quiet` (250 ms): holding ↓ in the list doesn't flicker the
  inspector. `ScrollArea` / `ModalBody` have one (`veil-color`, `fade-in()`): Settings' pane and
  Add project's body (a tab); main.slint has one for the window (a new screen or workspace). Use
  it only where the whole context changes: it blanks the area for a frame. The inspector instead
  crossfades between the summary and a project (both pages in one `GridLayout` cell,
  workspace-screen.slint) and swaps another project in place; a view switch doesn't fade. The
  page that comes in starts at the panel's top (`ScrollArea.jump-to(0)`, no glide) while the one
  fading out stays where it was (`summary-shift` draws the summary lower or higher for the fade);
  the pages follow `shown-kind`, which the change handler sets with `crossing`, so the outgoing
  page stays the same instance.
- **Smooth scrolling** (`ScrollArea`): wheel notches and `page` / `scroll-by` / `scroll-home` /
  `scroll-end` / `reveal` glide to a target (`Theme.scroll`, `Ease.scroll`) and retarget from where
  the content is; steps under half a notch (touchpads), the dragged thumb and resize clamps follow
  at once. The project list pages with PageUp / PageDown / Space / Home / End.
- **Whole pixels**: anything that moves with text in it (an entrance's rise, a row opening, the
  scroll offset) goes through `Px.snap(v, 1phx)`. The software renderer rounds each element on its
  own and text adds its own fraction, so at fractional offsets text wobbles against its frame.
- Submodule rows open and close: src/areas/workspace/view.rs `reflow` marks rows `enter` and
  keeps closed ones `leaving` for `Theme.reflow`; the row animates its height, clipped.
- Toasts in the stack open and close their slot with their entrance and exit.

**Icons**: `Icons.<name>` for the 48 lucide icons the React UI used (`ICONS` in
`tools/gen-icons.tsx`), plus
hand-made glyphs (`hangar-mark`, `github-mark`, `explorer-app`, `terminal-app`, `vscode-app`,
`win-min` / `win-max` / `win-restore` / `win-close`, `check-mark`; the window chrome's brand
is the full-colour app icon instead, `ui/shell/brand/`) and rotation frames
(`loader-circle-frames`, `chevron-right-frames`, `chevron-down-frames`). Another lucide
icon: add its name to `ICONS` in `tools/gen-icons.tsx`, then `cd app/tools; bun install;
bun gen-icons.tsx` (lucide-react is pinned to 1.81.0, so the existing icons come out
byte-identical).

## How it was checked

- Before the cut-over, a React harness page (`measure/react-kit.html`, removed with the React
  UI; it's in the git history) drew the same samples as the gallery with the real stylesheets,
  and headless Chrome captured it (Blink, as WebView2; same fonts). `measure/shot.ps1`
  captures the app or the gallery (`HANGAR_GALLERY_SCROLL` scrolls it), and
  `measure/compare.ps1` stacks the same region of both, magnified. Buttons (every kind and
  state), inputs, search, checkboxes, segmented, pills, chips, callouts, progress, the update
  and switcher buttons, toasts and tooltips were compared in both themes and fixed until they
  matched (weights and line heights above came out of this).
- Resize (`measure/drag.ps1` + `measure_right.py`, dark theme, start screen,
  software renderer): close button off by more than 2 px in **0 / 70** frames, worst 0 px.
- Integration (phase 2a), against the Tauri build of the same commit on one throwaway
  workspace: the workspace screen (summary, hover, selection, submodules, Reference, search,
  context menu), the switcher, Add project's four tabs, Settings' five tabs and the start
  screen, the start area's dialogs, EnvBlocker and StartError (against its React harness),
  light and dark, checked at full size for text weight and line height: mean per-channel
  difference 0.4-5 of 255 (text antialiasing: WebView2 draws ClearType, Slint grayscale; the
  backdrop blur); window geometry identical. Fresh start on the workspace screen: first frame
  ~110 ms (Tauri 430-560), 1 process, ~14.7 MB private (Tauri 7 processes, ~250 MB). Resize
  frame (release): ~8-12 ms at 1320 x 820, 12-22 ms at 3300 x 1380 (machine under load).
  Details in the shared notes (`phase2-integration.md`).
- Memory while it runs (release, `--features drive`, test identities, `runtime-memory.md` in the
  shared notes): each window's frame buffer is width x height x 4 (+14 MB maximized at 3440 x
  1440; a minimized window's client area is 144 x 19, so its buffer shrinks to that). The
  process uses Windows' segment heap (`assets/hangar.rc`): the default heap kept freed memory
  committed after bursts. Fetch all / Pull all reload statuses 32 at a time.
- Smooth scrolling (release, 80 projects, real wheel): a fast 20-notch spin kept the display's
  ~6 ms pace, render median 1.3 ms, worst 2.2 ms.
- Selection indicators on long jumps (release, `--features framelog,drive`, 6.2 ms frames):
  24 list rows used to move up to 229 px in one frame and 28 sidebar items 142 px; now the
  most any indicator moves in a frame is 25 px (a hop at the reach), and a far jump's
  indicator 4.5 px (list) / 2.3 px (sidebar).
- Transitions (motion polish), release, `HANGAR_FRAMELOG`, 80 projects, 1306 x 813: every glide
  and fade kept the display's ~6 ms frame pace (render median 1.5-2.9 ms, worst 6.2 ms, the
  workspace switch's whole-window fade); idle CPU 0 afterwards; resize drift still 0 / 70; first
  frame and memory as before. Details in `motion-polish.md` in the shared notes.

## Known differences from the WebView2 UI

- `backdrop-filter: blur(4px)` behind dialogs isn't reproduced (Slint has no backdrop blur;
  a blurred snapshot via `Window::take_snapshot` is possible if it matters).
- The software renderer can't scale or rotate: `scale(0.98)` on a pressed button and
  `scale(0.97)` on a pressed chip shrink the face only (the label stays); the `0.985` / `0.97`
  scale of the modal, popover and toast entrances is left out (they fade and slide);
  spinners and turning chevrons use pre-rotated frames.
- Slint's drop shadow follows the element's fill alpha (CSS `filter: drop-shadow`), so a
  hovered default button (translucent fill) casts a fainter xs shadow than in CSS.
- Text: Slint rasterizes in grayscale (no ClearType colour fringes) and without DirectWrite's
  vertical hinting, so some glyphs sit up to a pixel lower or end a pixel shorter at the top.
  The weight matches: the vendored renderer applies Chrome's text gamma and contrast (without
  it, light-on-dark text looked a weight lighter). Monospaced text wraps like CSS's
  `overflow-wrap: anywhere` where it was ported (the inspector's remotes); elsewhere
  char-wrap breaks at the width limit rather than after a hyphen.
  `font-variant-numeric: tabular-nums` isn't available; password bullets are larger.
- Text fields' right-click menu is the kit's own (Cut / Copy / Paste / Select all, in the
  look of the context menu), not Chromium's: no Undo, no spelling, and it closes at once
  rather than animating out. A text input outside the kit's fields gets it from a
  `TextMenuArea` (the project title editor; the selectable text in Settings, which is
  read-only and so offers Copy and Select all). The menu takes the focus while it is open:
  an input that acts on losing the focus must wait for it to close (the title editor's
  `left`).
- Tab order is Slint's (no focus trap, as in React); a modal takes focus when it opens so
  Esc reaches it.
- Wheel scrolling uses Chromium's 100 px a notch with a 120 ms ease, not Chromium's exact
  smooth-scroll curve.
- Deliberate: dialogs, menus, popovers, tooltips and toasts animate out when they close, and
  selections glide, replaced content fades in, submodule rows open and close, hover appears
  at once (see the kit section); React unmounts and snaps. Add project's History hint keeps the taller
  wording's height (React's dialog jumped by a line when the option changed).
- Deliberate: the top bar and the start screens' title bar show the app icon (28 / 16 px, a
  pre-rendered bitmap per display scale: the software renderer samples a bitmap drawn at
  another size, and would rasterize an SVG again on every frame), not the flat mark.
- Deliberate: the workspace overview (the right panel with nothing selected,
  `areas/workspace/summary.slint` + `summary.rs`) isn't React's Summary, whose count tiles
  repeated the sidebar. It shows the workspace folder's launchers, the active repos by state
  on one bar with the last fetch (hangar-core `GitStatus.last_fetch`: FETCH_HEAD's time) and
  Fetch all / Pull all, Needs attention with the reasons (changes, unpushed, behind, diverged,
  detached, no upstream, another branch than the default, submodule work), folders to adopt in
  place, and the latest commits. The page that comes in starts at the panel's top when it
  switches between the overview and a project (the one fading out keeps its place). It follows
  the motion rules: everything in it changes in place, hover at once in and fading out, the
  launcher lift and the attention chevron in whole pixels, and long names elide or wrap
  anywhere without widening the panel.

## Windows, second launch and packaging hooks

- `src/windows.rs` opens windows like Tauri did: "main" centred (by its inner size, as tao),
  later ones cascaded by Windows, each with its own `Ctx`, jobs and close guard; Hangar exits
  after the last one, which also decides what a plain start reopens.
- A second launch (`src/instance.rs`): `--workspace <p>` focuses the window showing it, a
  plain launch the window used last, `--new-window` (and a workspace no window shows) opens a
  window; minimized windows are restored; `check_for_update_soon()` runs.
- Startup order (`run` in lib.rs): the log file and its panic hook (hangar-core `logfile::init`;
  after a panic the next start's first window says where the log is, and Settings > About
  has "Open log"),
  `updates::finish_update()` (`--after-update <pid>`: wait for the old
  copy, delete `hangar.exe.old`), the single-instance check, the taskbar ID, the Tauri
  WebView2 profile cleanup (background thread, `src/legacy.rs`), long paths, jump list, update
  watch, then the first window.
- `assets/hangar.rc` is a template: build.rs fills in the icon path and the Cargo version
  (VERSIONINFO with the Tauri exe's fields), so `packaging/build-release.ps1` can check it.
- Release profile: fat LTO, codegen-units 1 (16 for the UI crate), strip, panic abort,
  software renderer only:
  24.0 MB (23.5 before the workspace overview and the brand bitmaps, 23.2 before the transitions). Thin LTO was 1.1 MB bigger, the OpenGL renderer 0.8 MB, the gallery 1.8 MB;
  opt-level "s" for the generated UI code would save ~4 MB more but makes a resize frame
  20-40 % slower, so it isn't used. Tauri's exe is 8.2 MB (the UI is a 375 KB JS bundle run
  by the separately installed WebView2). With the UI in its own crate the exe is 22 KB bigger
  (24.01 MB), frame times unchanged. 16 codegen units for the UI crate alone (fat LTO kept)
  cut a clean release build from ~5.5 to ~4.5 min with the same frame times; the exe grows
  0.2 MB, a cost taken for the quicker builds.

## Gotchas

- **Focus can vanish.** When the focused element is destroyed (a tab switch, a closing
  popover, a clicked button that disappears), Slint leaves nothing focused and key events go
  nowhere, while React's window listeners keep working. The window takes the focus back when
  a menu or popover closes (main.slint `focus-window()`, called from overlay.rs before the
  press that closed it is handled) and dialogs take it back when their tab changes
  (`focus-dialog()`); do the same for anything new that can lose it.
- **Line heights.** Slint makes every line natural height x line-height-factor, half-leading
  included, so never pad text by half-leading on top. The natural height depends on the font
  (Segoe UI Variable ~1.33 em, Cascadia Mono ~1.16 em): take the factor from a hidden
  ten-line probe, in a zero-size box (a component is as big as its largest child), and give
  multi-line blocks an exact height (Slint rounds a text block up to whole pixels):
  `KvText` (areas/workspace/common.slint) and the kit's `Callout` do this. A Text whose height
  depends on its width can't sit in a FlexboxLayout (binding loop): use one-line words there.
  A fixed-height child of a HorizontalLayout sits at the top, not centred like CSS's
  `align-items: center`.
- **A root `opacity`, `visible` or drop shadow makes Slint inline the component at every
  use** (Button, TextField and Checkbox put theirs on an inner wrapper for that reason).
- **Nested function calls in .slint can explode.** The compiler inlines calls by
  substituting arguments, so `f(g(h(x)))` with `x` used several times inside grows the
  generated Rust exponentially: one easing helper produced 104 MB of Rust and rustc took all
  64 GB of RAM. Pass intermediate results through `let`. `ui/build.rs` stops at 40 MB of
  generated code (it is named after the root file: `main.rs` in release builds,
  `with-gallery.rs` in debug ones); the UI is ~26 MB today, ~31 MB with the gallery.
- **A `for` builds every row**, on screen or not: a project-list row is ~60 KB, an Add project
  repo row ~80 KB (600 repos were +50 MB). A list that can run to hundreds builds only the rows
  near the view: Add project's `RepoList` gives every repo a slot as tall as its item and puts the
  item in it only within a box's height of `ScrollArea.drawn-y` (the slots keep the list's
  layout and accessibility).
- rustc overflows its stack on the generated code without `RUST_MIN_STACK`
  (`.cargo/config.toml` sets it).
- Reserved property names on components: `padding*`, `row`, `focus()` and `clear-focus()`
  (use `forward-focus`), `clip` only on a `Rectangle`. Elements inside `if` / `for` can't be
  named from outside them. A component used outside a layout needs an explicit size (it
  doesn't fill its parent); a plain `Rectangle` does fill it.
- `accessible-role: text` inside a component with a `text` property resolves to the property:
  write `AccessibleRole.text`.
- CSS padding sits inside the 1 px border: add the border to Slint layout paddings.
- Commands run from Claude's bash tool write to an MSIX-private HKCU / AppData; run the app
  from pwsh. In PowerShell `$h` and `$H` are the same variable.
