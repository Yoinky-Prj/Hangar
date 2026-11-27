# Hangar (Slint)

The Slint version of Hangar's UI: package `hangar`, binary `hangar.exe`. It replaces the React +
WebView2 UI in `src/` and the Tauri shell in `src-tauri/`; the backend is `crates/hangar-core`,
called directly. This crate is the **foundation** (phase 0b): theme, widget kit, window shell,
backend bridge, gallery, and a stub with its final interface for every screen and dialog.
Phase 1 fills the stubs, one session per area, each in its own files (see
[Ownership](#ownership)).

```powershell
cd app
cargo run --release              # the app (debug builds use their own settings, see below)
cargo run --release -- --gallery # every widget in every state, light and dark side by side
```

- `--gallery=light` / `--gallery=dark` opens one gallery window; its header switches the theme
  (System / Light / Dark) and Reduce motion.
- `--theme light|dark` (or `HANGAR_THEME`) pins the app's colours; by default they follow
  Windows' app mode, live.
- `HANGAR_RENDERER=femtovg` uses the OpenGL renderer; the default is the software renderer
  (it keeps the UI attached to the window while resizing).
- `HANGAR_IDENTIFIER=<id>` picks where settings and the GitHub sign-in live. **Debug builds
  default to `io.hangar.desktop.slint-dev`**, so development never touches the real settings;
  release builds use the real ones (`io.hangar.desktop`, the Tauri app's), as the shipped exe
  must. hangar-core's jump-list refresh uses `io.hangar.desktop.dev` in debug builds and the
  real app ID in release builds, so test with debug builds (or a release build only on the
  start screen).
- Commands run from Claude's bash tool run inside the Claude app's MSIX container: their
  writes to HKCU and AppData go to a private copy. Run the app from pwsh to see real effects.

The first build takes a few minutes (libgit2, reqwest). `cargo check -j 2` is the cheap way
to see compile errors.

## Crate layout

```
app/
  Cargo.toml, build.rs      slint-build of ui/main.slint (+ a size guard), the exe icon
  .cargo/config.toml        RUST_MIN_STACK for rustc (Slint's generated code is deep)
  assets/                   app icons, hangar.rc
  tools/gen-icons.tsx       generates ui/icons/** and ui/kit/icons.slint from lucide-react
  measure/                  resize / memory measuring scripts, shot.ps1
  ui/
    main.slint              AppWindow: routes, floating layers, shortcuts, exports for Rust
    theme.slint             Theme (every token of tokens.css), Ease, Mix, Tone
    api/types.slint         the src/api.ts types as Slint structs (shared)
    kit/                    the widget kit (kit.slint re-exports everything)
    icons/                  generated SVGs: lucide/, frames/ (rotation frames), custom/
    shell/                  App + Caption globals, window chrome, StubNote
    areas/<area>/           one folder per phase-1 area (api.slint = its interface)
    gallery/gallery.slint   GalleryWindow (--gallery)
  src/
    main.rs                 startup (hangar-core's order), --gallery, renderer, identifier
    ui.rs                   the generated Slint code (`ui::AppWindow`, `ui::ProjectEntry`...)
    convert.rs              hangar-core structs -> Slint structs; util.ts helpers
    bridge.rs               worker threads / tokio -> results on the UI thread; events
    jobs.rs                 jobs.ts: running jobs for the close guard
    theme.rs                Windows app mode + "Animation effects", live
    platform.rs             HWND, window messages, clipboard, folder picker
    frame.rs                frameless window (caption hit-testing from the Caption global)
    shell/                  Ctx (shared state), boot / routing, toasts, overlay input hook
    areas/<area>            one Rust module per phase-1 area, entry point `install(ctx)`
    gallery.rs              opens the gallery windows
```

## Ownership

Phase 1 runs one session per area, in parallel. Each area changes only its own files; the
foundation files are frozen (if the kit or a shared type has to change, say so in the shared
notes folder, or build an area-local widget in your own folder).

| Area | Owns (UI) | Owns (Rust) | Its registration lines | Replaces |
| --- | --- | --- | --- | --- |
| **workspace** | `ui/areas/workspace/**` | `src/areas/workspace/**` | `export { WorkspaceApi, BranchesApi } ...` in `ui/main.slint`; `workspace::install(ctx);` in `src/areas/mod.rs` | WorkspaceScreen, Sidebar, ProjectList, DetailPanel (+ SubmoduleDetail, Summary), Branches, Launchers |
| **add-project** | `ui/areas/add-project/**` | `src/areas/add_project.rs` (may become a folder) | `export { AddProjectApi } ...`; `add_project::install(ctx);` | AddProjectDialog |
| **settings** | `ui/areas/settings/**` | `src/areas/settings.rs` (may become a folder) | `export { SettingsApi } ...`; `settings::install(ctx);` | SettingsDialog (all tabs) and its About tab (Update.tsx AboutTab) |
| **start** | `ui/areas/start/**` | `src/areas/start/**` | `export { PickerApi, SwitcherApi, SetupApi, UpdateApi, CloseGuardApi } ...`; `start::install(ctx);` | StartScreens (Splash, StartError, EnvBlocker, WorkspacePicker), WorkspaceSwitcher, WorkspaceSetup, UpdateButton + UpdateDialog, CloseGuard |
| foundation (frozen) | `ui/main.slint` (except the area lines), `ui/theme.slint`, `ui/kit/**`, `ui/icons/**`, `ui/api/**`, `ui/shell/**`, `ui/gallery/**` | `src/main.rs`, `ui.rs`, `convert.rs`, `bridge.rs`, `jobs.rs`, `theme.rs`, `platform.rs`, `frame.rs`, `shell/**`, `gallery.rs`, `src/areas/mod.rs` (except the area lines), `build.rs`, `tools/`, `measure/` | | App.tsx, common.tsx, Tooltips.tsx, TitleBar.tsx, Brand.tsx, the styles |

Rules:
- A new global in your area: declare it in your `api.slint` and add its name to **your** export
  line in `ui/main.slint`. Structs and enums need no export (Slint generates every type the
  UI uses). New Rust modules go under your folder.
- Cross-area calls go through the `App` global (below), never by importing another area's
  files. The only cross-area imports are the start area's `UpdateButton` and
  `WorkspaceSwitcherButton`, placed by the shell's title bars: keep them property-free
  (apart from `preview` / `force-shown`).
- New Cargo dependencies: a commit of its own that only touches `app/Cargo.toml` and
  `Cargo.lock`, mentioned in the notes folder (other areas may add some too). `Cargo.lock` was
  seeded from `crates/hangar-core/Cargo.lock`; keep hangar-core's packages at those versions.
- Build with `cargo check -j 2` while iterating; release builds peak at about 2.3 GB of RAM
  per rustc. `build.rs` refuses to go on if the generated Rust passes 40 MB (see Gotchas).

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

## The stubs and their interfaces

An area's interface is its `ui/areas/<area>/api.slint`: one global per React component (or
group), whose properties are that component's props and state and whose callbacks are its
handlers; comments name the React prop each member stands for. Components in the area's
other .slint files take the React props as Slint properties (data React derives from
`projects` / `statuses` arrives precomputed: Slint can't filter arrays). Each stub shows a
`StubNote` ("X (stub) · Port of src/components/X.tsx") where the real UI goes; delete it when
you port. Each Rust module has one entry point, `install(ctx)`, and a comment at its top
listing what is left to port.

| Area | Globals | Components |
| --- | --- | --- |
| workspace | `WorkspaceApi` (view, search, sort, selection, rows, counts, bulk progress, the right panel, the context menu, every `Actions` callback), `BranchesApi`; structs `ViewRef`, `ListRow`, `ViewCounts`, `SubIssues` | `WorkspaceScreen` (lays out the shell's `TopBar`, the three panes and the row context menu), `Sidebar`, `ProjectList`, `DetailPanel`, `SubmoduleDetail`, `Summary`, `BranchesSection`, `OpenButtons` |
| add-project | `AddProjectApi` (tab, busy + job progress, the four tabs' fields) | `AddProjectDialog` (780 px, tall, tabs, footer with JobBar / Cancel) |
| settings | `SettingsApi` (tab, GitHub sign-in, categories, workspace removal, About, `show-about-slint`) | `SettingsDialog` (flush modal with the section nav), `AboutTab` with the **AboutSlint slot** |
| start | `PickerApi`, `SwitcherApi`, `SetupApi`, `UpdateApi` (+ `UpdatePhase`), `CloseGuardApi` | `Splash` (done), `StartError`, `EnvBlocker`, `WorkspacePicker`, `WorkspaceSwitcherButton` (done) + `WorkspaceSwitcherPopover`, `WorkspaceSetupDialog`, `UpdateButton` (done) + `UpdateDialog`, `CloseGuardDialog` |

The stubs are wired to hangar-core enough to use the app end to end: boot reopens the last
workspace (or the jump-list one) or shows the picker; the picker opens or sets up a folder
(native folder picker); the workspace screen scans the projects, filters by view and search,
selects, opens in VS Code / Explorer and has a two-item context menu; the switcher lists,
filters and switches; the dialogs open and close; "Check for updates" works; closing asks
while jobs run.

**AboutSlint slot**: `SettingsApi.show-about-slint` (off) shows Slint's `AboutSlint` widget in
the About tab, for the royalty-free licence's attribution. Turn it on (or drop it for a badge
on a public page) when the licence choice is made.

Shared API types are in `ui/api/types.slint` (`ProjectEntry`, `GitStatus`, `SubmoduleInfo`,
`BranchList`, `Account`, `GhRepo`, `WorkspaceSummary`, `JobProgress`, ...), filled from
hangar-core's structs by `src/convert.rs` (`convert::project`, `git_status`, `submodule`,
`branch_list`, `account`, `gh_repo`, ... plus util.ts's `rel_time`, `until_time`,
`short_path`, `base_name`, `same_path`, `repo_label`, `project_titles`, `uncommitted`,
`fmt_bytes`). Slint has no null: see the mapping at the top of that file. `ProjectEntry`
carries `title`, `title-owner`, `title-name` and `subtitle` precomputed.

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
| `Modal`, `ModalTabs`, `ModalBody`, `ModalFooter` | common.tsx `Modal`, `Tabs`, `.modal-*` | inherit `Modal` (`title`, `dialog-width`, `tall`, `locked`, `close`) and put the parts inside; tabs `tabs: [TabItem]`, `value`, `disabled`, `locked`; body `flush`, `locked`, `spacing` |
| `ContextMenu` | common.tsx `ContextMenu` | `at-x` / `at-y` (window coordinates), `items: [MenuEntry]`, `activated(id)`, `closed` |
| `Popover` | the `.ws-pop` frame | `at-x` / `at-y`, `panel-width`, `anchor: Rect`, `dismissed`, children |
| `TooltipLayer`, `TipTrigger`, `TooltipBox` | Tooltips.tsx (`title=`) | widgets take `tooltip`; add a `TipTrigger` to your own elements |
| `ComboList` | `.combo-list` | `items: [ComboItem]`, `current`, `pick(i)` |
| `Hint`, `Mono`, `Caps`, `Heading` | `.hint`, `.mono`, section caps, dialog h2 | text styles |
| `Shadow`, `Specular`, `FocusOutline`, `FocusRing` | box-shadow layers, inset highlight, `:focus-visible` outline, input ring | building blocks for area widgets |

Every interactive widget has `preview: Preview.none / hover / active / focus` to force a state
(the gallery uses it). Focus rings follow `:focus-visible`: they appear after keyboard input,
not after a click (`FocusState.keyboard`, set in src/shell/overlay.rs). Floating pieces close
on an outside press the way React's document listeners do: src/shell/overlay.rs watches the
press before Slint handles it and still lets it through.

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
- Memory: ~11 MB private at the start screen. Release build: about 2 min incremental, peak
  2.3 GB per rustc; exe ~21 MB (libgit2, TLS and the software renderer included).

## Known differences from the WebView2 UI

- `backdrop-filter: blur(4px)` behind dialogs isn't reproduced (Slint has no backdrop blur;
  a blurred snapshot via `Window::take_snapshot` is possible if it matters).
- The software renderer can't scale or rotate: `scale(0.98)` on a pressed button and
  `scale(0.97)` on a pressed chip shrink the face only (the label stays); the `0.985` / `0.97`
  scale of the modal, popover and toast entrances is left out (they fade and slide);
  spinners and turning chevrons use pre-rotated frames.
- Slint's drop shadow follows the element's fill alpha (CSS `filter: drop-shadow`), so a
  hovered default button (translucent fill) casts a fainter xs shadow than in CSS.
- Text: Slint rasterizes without DirectWrite's contrast boost, so text, light-on-dark text
  most, looks a touch thinner; `font-variant-numeric: tabular-nums` isn't available; password
  bullets are larger.
- Text fields have no right-click menu (Chromium's Cut / Copy / Paste); Slint's
  `ContextMenuArea` could add one in the kit's look.
- Segmented options aren't Tab stops yet. Tab order is Slint's (no focus trap, as in React);
  a modal takes focus when it opens so Esc reaches it.
- Wheel scrolling uses Chromium's 100 px a notch with a 120 ms ease, not Chromium's exact
  smooth-scroll curve.

## For phase 2 (cut-over)

- Single-instance handoff (a second launch passes its arguments, then
  `check_for_update_soon()`), see `main.rs` TODO and hangar-core's README.
- packaging's notes: on `--after-update <pid>` wait for the pid before anything (hangar-core's
  `finish_update` does it); delete the Tauri WebView2 profile
  (`%LOCALAPPDATA%\io.hangar.desktop\EBWebView`) in the background; add a VERSIONINFO with
  the tag's version to `assets/hangar.rc`.
- `Account.avatar` and `App.icons` (VS Code's logo, a data URL from `app_icons`) aren't
  loaded yet: they need an HTTP fetch / PNG decode (the workspace and settings areas use them).

## Gotchas

- **Nested function calls in .slint can explode.** The compiler inlines calls by
  substituting arguments, so `f(g(h(x)))` with `x` used several times inside grows the
  generated Rust exponentially: one easing helper produced 104 MB of Rust and rustc took all
  64 GB of RAM. Pass intermediate results through `let`. `build.rs` stops at 40 MB of
  generated code; the whole UI is ~18 MB today (half of it the gallery).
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
