# Hangar (Slint)

The Slint version of Hangar's UI: package `hangar`, binary `hangar.exe`. It replaces the React +
WebView2 UI in `src/` and the Tauri shell in `src-tauri/`; the backend is `crates/hangar-core`,
called directly. Built in phases: the foundation (theme, widget kit, window shell, backend
bridge), four areas ported in parallel (workspace, add-project, settings, start), then
integration (phase 2a: second-launch handoff, several windows, packaging hooks, parity pass).
React and Tauri stay in the repo until the cut-over (phase 2b).

```powershell
cd app
cargo run                                # debug build: its own settings (io.hangar.desktop.slint-dev)
cargo run -- --gallery                   # every widget in every state, light and dark (debug builds)
$env:HANGAR_IDENTIFIER = "io.hangar.desktop.test"; cargo run --release   # release, test identity
```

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

The first build takes a few minutes (libgit2, reqwest; debug builds optimize their
dependencies too, so a debug window renders at near release speed). `cargo check -j 2` is the
cheap way to see compile errors.

## Crate layout

```
app/
  Cargo.toml, build.rs      slint-build of ui/main.slint (+ a size guard), the exe icon
  vendor/                   Slint's software renderer with Chrome's text gamma (HANGAR-PATCH.md)
  .cargo/config.toml        RUST_MIN_STACK for rustc (Slint's generated code is deep)
  assets/                   app icons, hangar.rc
  tools/gen-icons.tsx       generates ui/icons/** and ui/kit/icons.slint from lucide-react
  measure/                  resize / memory measuring scripts, shot.ps1
  ui/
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
    main.rs                 startup (hangar-core's order), --gallery, renderer, identifier
    instance.rs             single instance: the lock and the second-launch handoff
    windows.rs              the process's windows ("main", "w1"...), what a second launch opens
    legacy.rs               cleans up after the Tauri version (its WebView2 profile)
    drive.rs                debug builds: HANGAR_DRIVE, scripted input and snapshots
    ui.rs                   the generated Slint code (`ui::AppWindow`, `ui::ProjectEntry`...)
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
| foundation | `ui/main.slint`, `theme.slint`, `kit/**`, `icons/**`, `api/**`, `shell/**`, `gallery/**` | `main.rs`, `instance.rs`, `windows.rs`, `ui.rs`, `convert.rs`, `bridge.rs`, `jobs.rs`, `theme.rs`, `platform.rs`, `frame.rs`, `legacy.rs`, `drive.rs`, `shell/**`, `gallery.rs`, `build.rs` | App.tsx, common.tsx, Tooltips.tsx, TitleBar.tsx, Brand.tsx, the styles, src-tauri's shell |

- A new global: declare it in the area's `api.slint` and add it to that area's export line in
  `ui/main.slint`. Structs and enums need no export.
- Cross-area calls go through the `App` global (below); the only cross-area imports are the
  start area's `UpdateButton` and `WorkspaceSwitcherButton` (title bars) and its `AboutTab`
  (Settings).
- `Cargo.lock` was seeded from `crates/hangar-core/Cargo.lock`; keep hangar-core's packages at
  those versions.
- Build with `cargo check -j 2` while iterating; a release build peaks at about 2.5 GB of RAM
  for the hangar crate (fat LTO a little more). `build.rs` refuses to go on if the generated
  Rust passes 40 MB (see Gotchas).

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
clicks, keys, `snap`, per window), `HANGAR_FAKE_GITHUB=1` and `HANGAR_PICK_FOLDER=<path>`
(add-project), `HANGAR_SETTINGS=<tab>[,state...]` (settings/preview.rs), `HANGAR_TEST_*`
(start/testing.rs).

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
  `Ease.spring` = `--ease-spring`; easing properties can't be exposed to Rust).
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
| `Segmented` | `.segmented` | `items: [SegmentItem]`, `value`, `changed-to` |
| `Pill` | `.pill` and its tones | `text`, `tone` ("" / ok / warn / danger / accent / violet / teal / projects / reference / archive), `dot`, `icon`, `mono`, `in-card`, `tooltip` |
| `BranchPill`, `PillLink` | `.branch-pill`, `button.pill-link` | `branch` / `text`, `tooltip`, `clicked` |
| `Dot`, `CategoryChip`, `CategoryToggle` | `.dot`, `span.cat-chip`, `button.cat-chip` | `color`, `name`, `on`, `clicked` |
| `Callout` | `.callout` (+ `warn`, `danger`) | `tone`, `icon`, `text`, children |
| `Card`, `KvRow` | `.card`, `.kv` | `title`, children / `key`, `value`, `mono` |
| `ProgressBar`, `JobBar` | `.progress` (+ `indeterminate`), JobBar | `value` 0..1, negative = indeterminate; `label` |
| `Kbd`, `KbdHint` | `kbd`, `.kbd-hint` | `text` |
| `EmptyState` | `.empty` + `.empty-icon` | `icon`, `text`, children (actions) |
| `PanelCard` | `.panel-card` (start screens) | children, `inset`, `spacing` |
| `ScrollArea` | the 8 px overlay scrollbar | `content-height`, `scroll-y`, `inner-width`, `gutter-both`, `reveal(top, h)`, `scroll-to(y)` |
| `Toast`, `ToastStack` | `.toast`, `.toasts` | the window has the stack: call `App.toast(kind, text)` |
| `Modal`, `ModalTabs`, `ModalBody`, `ModalFooter` | common.tsx `Modal`, `Tabs`, `.modal-*` | inherit `Modal` (`title`, `dialog-width`, `tall`, `locked`, `close`, `closing`, `handover`) and put the parts inside; tabs `tabs: [TabItem]`, `value`, `disabled`, `locked`; body `flush`, `locked`, `spacing` |
| `ContextMenu` | common.tsx `ContextMenu` | `at-x` / `at-y` (window coordinates), `items: [MenuEntry]`, `closing`, `activated(id)`, `closed` |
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

**Icons**: `Icons.<name>` for every lucide icon imported in `src/components` (48), plus
hand-made glyphs (`hangar-mark`, `github-mark`, `explorer-app`, `terminal-app`, `vscode-app`,
`win-min` / `win-max` / `win-restore` / `win-close`, `check-mark`) and rotation frames
(`loader-circle-frames`, `chevron-right-frames`, `chevron-down-frames`). Another lucide
icon: import it in a React file or add it to `EXTRA` in `tools/gen-icons.tsx` and run
`bun app/tools/gen-icons.tsx` from the repo root (after `bun install`); that's a foundation
file, so ask, or put an SVG in your area folder.

## How it was checked

- `measure/react-kit.html` draws the same samples as the gallery with the real stylesheets
  (served by `bun run dev`; states forced with classes; `?dark` for the dark theme).
  `measure/react-shot.ps1` captures it with headless Chrome (Blink, as WebView2; same fonts),
  `measure/shot.ps1` captures the app or the gallery (`HANGAR_GALLERY_SCROLL` scrolls it), and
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
- Text fields have no right-click menu (Chromium's Cut / Copy / Paste); Slint's
  `ContextMenuArea` could add one in the kit's look.
- Segmented options aren't Tab stops yet. Tab order is Slint's (no focus trap, as in React);
  a modal takes focus when it opens so Esc reaches it.
- Wheel scrolling uses Chromium's 100 px a notch with a 120 ms ease, not Chromium's exact
  smooth-scroll curve.
- Deliberate: dialogs, menus, popovers, tooltips and toasts animate out when they close (see
  the kit section); React's unmount at once. Add project's History hint keeps the taller
  wording's height (React's dialog jumped by a line when the option changed).

## Windows, second launch and packaging hooks

- `src/windows.rs` opens windows like Tauri did: "main" centred (by its inner size, as tao),
  later ones cascaded by Windows, each with its own `Ctx`, jobs and close guard; Hangar exits
  after the last one, which also decides what a plain start reopens.
- A second launch (`src/instance.rs`): `--workspace <p>` focuses the window showing it, a
  plain launch the window used last, `--new-window` (and a workspace no window shows) opens a
  window; minimized windows are restored; `check_for_update_soon()` runs.
- Startup order (main.rs): `updates::finish_update()` (`--after-update <pid>`: wait for the old
  copy, delete `hangar.exe.old`), the single-instance check, the taskbar ID, the Tauri
  WebView2 profile cleanup (background thread, `src/legacy.rs`), long paths, jump list, update
  watch, then the first window.
- `assets/hangar.rc` is a template: build.rs fills in the icon path and the Cargo version
  (VERSIONINFO with the Tauri exe's fields), so `packaging/build-release.ps1` can check it.
- Release profile: fat LTO, codegen-units 1, strip, panic abort, software renderer only:
  23.2 MB. Thin LTO was 1.1 MB bigger, the OpenGL renderer 0.8 MB, the gallery 1.8 MB;
  opt-level "s" for the generated UI code would save ~4 MB more but makes a resize frame
  20-40 % slower, so it isn't used. Tauri's exe is 8.2 MB (the UI is a 375 KB JS bundle run
  by the separately installed WebView2).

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
  64 GB of RAM. Pass intermediate results through `let`. `build.rs` stops at 40 MB of
  generated code (it is named after the root file: `main.rs` in release builds,
  `with-gallery.rs` in debug ones); the UI is ~24 MB today, ~29 MB with the gallery.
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
