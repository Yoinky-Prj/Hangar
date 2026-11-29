# Packaging the Slint hangar.exe

The release pipeline for the native (Slint) `hangar.exe`. It is a drop-in
replacement for what `tauri build --bundles nsis` produces today: copies
installed by the Tauri installer update into the Slint version through their
own in-app updater, and uninstall cleanly afterwards. Since the cut-over
every published release is made with it.

| File | What it is |
| --- | --- |
| `installer.nsi`, `utils.nsh` | The NSIS installer for a plain exe, adapted from Tauri's template |
| `build-release.ps1` | exe + version -> the three release assets |
| `update-key.mjs` | makes the key that signs updates, and signs an installer with it |
| `../.github/workflows/build.yml` | builds `app/` and runs the tests on every push to main and every pull request |
| `test/test-installer.ps1` | Install / update / uninstall tests under a test identity |

## Building the release assets

```powershell
pwsh packaging/build-release.ps1 -Exe app/target/release/hangar.exe -Version 1.2.3
```

writes to `packaging/out/` (ignored by git), with today's names and format:

- `Hangar_1.2.3_x64-setup.exe`: the installer.
- `Hangar_1.2.3_x64-portable.exe`: the exe, copied.
- `latest.json`: `{ version, notes, pub_date, url, size, signature }`, the
  fields `updates.rs` reads (`struct Latest`); `url` is
  `https://github.com/<repo>/releases/download/v1.2.3/Hangar_1.2.3_x64-setup.exe`,
  `size` the installer's size in bytes, and `signature` the update key's
  signature of the installer (below), there when `HANGAR_UPDATE_KEY` is set.

Options: `-OutDir`, `-Tag` (default `v<version>`), `-Repository` (the
repository whose release holds the installer, for `latest.json`'s `url`;
default `$env:GITHUB_REPOSITORY`, else `Yoinky-Prj/Hangar`), `-Notes`, `-PublishedAt`
(default now, UTC), `-DownloadBaseUrl` (a local server instead of the release),
`-Icon` (default `app/assets/app-icon.ico`),
`-Makensis`. `-ProductName`, `-Publisher`, `-Identifier` and `-StartMenuFolder`
exist only for test builds.

The script refuses an exe whose version resource names another version. An
installed copy compares `latest.json`'s version with the version it reports;
if the exe reported an older one, every copy would be offered the update it
had just installed, over and over. An exe without a version resource only gets
a warning (the app has one: `app/assets/hangar.rc`, filled in by `build.rs`).

### Signed updates

An installed copy runs an update's installer only if Hangar's update key
signed it. Being the latest release's file isn't enough: someone who could
publish a release, but doesn't have the key, can't run code on installed
copies.

- The key is an Ed25519 pair. Its public half is
  `crates/hangar-core/update-key.pub` (one key per line, in base64), built
  into the app. Its private half is kept by whoever releases Hangar and is in
  no file here.
- What is signed is `hangar-update\n<version>\n` followed by the installer's
  bytes. The version is part of it so that an old, validly signed installer
  can't be put up again as a newer release.
- `build-release.ps1` signs when the private key is in `$env:HANGAR_UPDATE_KEY`
  (it runs `update-key.mjs sign`, which needs `node` or `bun`), and writes the
  signature to `latest.json`. It stops if that key isn't the private half of a
  key in `update-key.pub`: such a release would be refused by every copy.
  Without the variable it warns and writes no signature.
- The app (`updates.rs`) doesn't offer a newer release whose `latest.json`
  has no signature or whose installer isn't under this repository's releases,
  and after downloading it checks size and signature before anything runs. A
  download that fails the check is deleted.

```powershell
node packaging/update-key.mjs new                                   # a new key pair
node packaging/update-key.mjs sign 1.2.3 <installer>                # prints the signature
node packaging/update-key.mjs check 1.2.3 <installer> <signature>   # what an installed copy checks
```

`new` adds the public half to `update-key.pub` and writes the private half to
a file (by default `hangar-update-key.txt` in the home folder) without
showing it. A second `new` adds a second line: the app then accepts both keys,
which is how a key is replaced (copies must learn the new key from a release
signed with the old one before releases switch to it).

Versions up to 0.2.4 don't check a signature and ignore the field, so they
update to a signed release as before; from the first signed version on, an
unsigned release is not installed. A fork that publishes its own releases
needs its own key in `update-key.pub`, and its own addresses in `updates.rs`.

### NSIS

Stock NSIS 3 (3.13 tested) is enough: the installer uses no plugins beyond
those NSIS ships (verified by building with a copy of the NSIS tree that had
Tauri's `nsis_tauri_utils.dll` removed). `build-release.ps1` looks for
`makensis.exe` in this order:

1. `-Makensis`, then `$env:MAKENSIS`;
2. the copy Tauri's bundler downloaded, `%LOCALAPPDATA%\tauri\NSIS`;
3. the same copy where Windows puts it when `tauri build` ran from a
   Store-packaged app, such as the Claude desktop app or Windows Terminal from
   the Store: those apps' writes to AppData go to
   `%LOCALAPPDATA%\Packages\<package>\LocalCache\Local\tauri\NSIS`. On this
   machine that is where it is, under `Claude_pzs8sxrjxfjjc`;
4. `makensis` on PATH, then `Program Files (x86)\NSIS`.

Releases are packaged with the exact zip Tauri's bundler uses
(`tauri-apps/binary-releases`, `nsis-3.13.zip`, SHA-1
`DB14F8AF2EA346B786C6AE19343F61AAF5E09B8E`, the hash pinned in
tauri-bundler 2.10.6), checked against that hash.

## How an existing install upgrades

The installed Tauri app checks `latest.json` of the latest release at start
and every hour. When the user installs the update (the Tauri app's
`updates.rs`, `install_update`; in the git history), with the Slint installer
as the download:

1. The Tauri app downloads `Hangar_X.Y.Z_x64-setup.exe` to
   `%TEMP%\Hangar-update\Hangar-setup.exe`.
2. It renames its own running `hangar.exe` to `hangar.exe.old` (a running exe
   can be renamed, not overwritten).
3. It runs `Hangar-setup.exe /S /UPDATE` and waits. The installer:
   - takes the install folder from `HKCU\Software\Yoinky-Prj\Hangar` (default
     value), which Tauri's installer wrote: `D:\Apps\Hangar` on the user's
     machine, `%LOCALAPPDATA%\Hangar` by default;
   - asks Restart Manager who uses `<folder>\hangar.exe`: nobody, since the
     running exe is now `hangar.exe.old`, so the Tauri app keeps running;
   - writes the new `hangar.exe` and `uninstall.exe`, and the same registry
     values Tauri's installer wrote, with the new `DisplayVersion`;
   - leaves the shortcuts alone (`/UPDATE`); they point at the same path;
   - leaves `EBWebView` alone, because the running Tauri app's WebView2 holds
     it (see below);
   - exits with 0.
4. The Tauri app checks exit code 0 and that `hangar.exe` exists, starts
   `hangar.exe --after-update <its pid>` and exits.
5. The Slint app waits for that pid, deletes `hangar.exe.old`, then deletes
   the WebView2 profile (see below).

If step 2 fails (no write access to the folder), the Tauri app runs
`Hangar-setup.exe /P /UPDATE /R` instead and exits: the installer shows only
its progress window, Restart Manager closes the app if it's still running,
and `/R` starts the new version.

A user who downloads the setup and runs it gets Tauri's installer pages. The
"already installed" page offers "Uninstall before installing" (selected) or
"Do not uninstall". Uninstalling first runs the installed `uninstall.exe`
(Tauri's, for a Tauri install) in place, which shows its own confirmation
with "Delete the application data" unticked; then the new version installs
into the same folder, which the folder page shows (read from the registry).

Slint-to-Slint updates go the same way: the update code moved to
`crates/hangar-core/src/updates.rs` with the same switches, `--after-update`
and `hangar.exe.old`.

## Compatibility with Tauri's installer

Compared with Tauri's template as tauri-cli 2.12.6 (tauri-bundler 2.10.6, the
Tauri app's last versions) rendered it for the Tauri app's `tauri.conf.json`: `productName` Hangar,
`identifier` io.hangar.desktop, `publisher` Yoinky-Prj, `installMode`
currentUser, `startMenuFolder` Hangar, `homepage`, English only, LZMA,
`allowDowngrades` (default true). The registry values were also checked
against the user's real install (read only).

| | Tauri's installer | This installer |
| --- | --- | --- |
| Elevation | `RequestExecutionLevel user` | same |
| Default folder | `%LOCALAPPDATA%\Hangar` | same |
| Remembered folder | `HKCU\Software\Yoinky-Prj\Hangar`, default value; read when there's no `/D=` | same, so `D:\Apps\Hangar` stays `D:\Apps\Hangar` |
| Installer language | `HKCU\Software\Yoinky-Prj\Hangar`, `Installer Language` (MUI) | same |
| Uninstall entry | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Hangar`: `MainBinaryName`, `DisplayName`, `DisplayIcon` (`"<dir>\hangar.exe"`), `DisplayVersion`, `Publisher`, `InstallLocation` (`"<dir>"`), `UninstallString` (`"<dir>\uninstall.exe"`), `NoModify`, `NoRepair`, `EstimatedSize`, `URLInfoAbout`, `URLUpdateInfo`, `HelpLink` | the same 13 values, same formats; `EstimatedSize` counts hangar.exe + uninstall.exe as Tauri's does |
| Files | `hangar.exe`, `uninstall.exe` | same; also deletes a leftover `hangar.exe.old` |
| Start menu | `Programs\Hangar\Hangar.lnk`, AppUserModelID `io.hangar.desktop`; the folder picked on the page isn't stored, so the uninstaller looks in the default one | same |
| Desktop shortcut | finish-page checkbox (checked); always with `/S` or `/P`; never with `/UPDATE` or `/NS` | same |
| Switches | `/S`, `/P`, `/UPDATE`, `/NS`, `/R`, `/ARGS`, `/D=` | same |
| Running app | Restart Manager on `<dir>\hangar.exe`: OK/Cancel prompt; closed without asking with `/S` or `/P`; exit code 2 if it can't be closed in silent mode | same |
| Already installed | page: same version, upgrade or downgrade; "uninstall first" runs the installed uninstaller in place | same; versions compared with NSIS's `VersionCompare` instead of the semver plugin (release versions are always X.Y.Z) |
| Uninstaller | confirm page with "Delete the application data"; removes the exe, uninstall.exe, folder (if empty), uninstall entry, shortcuts it made (and unpins them), jump lists, the `Run` value; with the box ticked also `HKCU\Software\Yoinky-Prj\Hangar` and `%APPDATA%\io.hangar.desktop`, `%LOCALAPPDATA%\io.hangar.desktop` | same; also `hangar.exe.old`, and the WebView2 profile whether or not the box is ticked |
| Setup exe | version info `X.Y.Z.0`, product name, icon `icon.ico`, branding NSIS's default | same |
| Start the app | `/R` and the finish page, via `nsis_tauri_utils::RunAsUser` | `Exec`: a per-user installer runs unelevated, so the app does too (only "Run as administrator" on the setup would differ) |

Left out, because Hangar's config never used them: the WebView2 bootstrapper
(the Slint app needs no WebView2), migration from a WiX/MSI install (Hangar
only shipped NSIS), the per-machine and "both" modes, file associations, deep
links, resources and sidecar binaries, other languages, the downgrade block
(compiled out by `allowDowngrades: true`), uninstaller signing.

Since the keys, folder and switches are the same, going back works too: a
Tauri installer installs over a Slint install (not tested).

## WebView2 leftovers

`%LOCALAPPDATA%\io.hangar.desktop` holds only `EBWebView`, the WebView2
profile (97 MB on the user's machine): caches, GPU caches, component data.
Hangar's web UI stored nothing in the browser (no `localStorage`,
`sessionStorage` or IndexedDB in the React UI); settings are in
`%APPDATA%\io.hangar.desktop`, untouched. So the profile is junk once the app
is native, and is deleted, along with `%LOCALAPPDATA%\io.hangar.desktop` if
that leaves it empty.

The catch is timing: during the in-app update the Tauri app, and its WebView2,
are still running while the installer runs. A running WebView2 keeps
`EBWebView\lockfile` open without delete sharing (checked on three live
WebView2 profiles on this machine, one of them another Tauri app's: opening
`lockfile` for delete fails with a sharing violation), so:

- **Installer and uninstaller** (`RemoveWebView2Data` in `utils.nsh`): if
  `lockfile` can't be deleted, the profile is in use and is left whole, rather
  than half deleted under a running app. Outside update mode they first wait
  up to 5 s, because WebView2's processes outlive a Hangar that Restart
  Manager just closed by a moment. In update mode they don't wait (the old app
  is running by design, and the update shouldn't stall). The uninstaller does
  it even without "Delete the application data": for the Slint version this
  isn't app data.
- **The Slint app** does it for the main path, the in-app update from the
  Tauri version (`app/src/legacy.rs`, `remove_webview2_data`): after
  `finish_update` has waited for the old process, on a background thread, at
  every start (one `exists` check once it's gone; it also covers the portable
  exe). While the lockfile can't be deleted it retries for 30 s, then leaves
  the profile for the next start.

## What the Slint app must keep for this to work

The installer can only match Tauri's layout; these are the app's side of it:

- The exe is `hangar.exe`, and has the icon as its first icon resource
  (shortcuts and `DisplayIcon` use `hangar.exe,0`). `app/assets/hangar.rc`
  has it.
- It sets the AppUserModelID `io.hangar.desktop` (as `jumplist.rs` does), the
  ID on the shortcuts, so its windows group with the Start menu and taskbar
  pins; pins keep working because the exe path doesn't change.
- It reports the release's version (a release's build writes the tag into
  `app/Cargo.toml`, for `CARGO_PKG_VERSION`), and has a `VERSIONINFO` resource
  with that version too (`app/assets/hangar.rc`, filled in by `build.rs`), so
  `build-release.ps1` catches a mismatch.
- It treats itself as installed when `uninstall.exe` is next to it, reads
  `releases/latest/download/latest.json`, and installs updates with the same
  switches (`/S /UPDATE`, fallback `/P /UPDATE /R`): `hangar-core`'s
  `updates.rs` does.
- It keeps accepting the update key it was released with
  (`crates/hangar-core/update-key.pub`), and `latest.json` keeps the fields
  and the signed bytes described under "Signed updates": copies in use check
  new releases with the code and the key they already have.
- On `--after-update <pid>` it waits for that process before anything else,
  including its single-instance check (the old one still holds Tauri's), and
  deletes `hangar.exe.old`; then removes the WebView2 profile as above.
- Settings stay in `%APPDATA%\io.hangar.desktop` and the sign-in under the
  credential service `io.hangar.desktop` (`hangar-core`'s `paths.rs`).

## Tests

`test/test-installer.ps1` builds test installers and runs them under a test
identity: product `HangarPkgTest`, publisher `HangarPkgTestPub`, identifier
`io.hangar.pkgtest`, its own keys, data folders and shortcuts, a scratch
install folder. It refuses Hangar's identity and `D:\Apps\Hangar`, refuses to
start over leftovers of an earlier run (`-CleanOnly` removes them), and
removes everything it installed at the end, pass or fail.

```powershell
pwsh packaging/test/test-installer.ps1 -Payload app\target\release\hangar.exe -TauriNsisDir <tauri>\src-tauri\target\release\nsis\x64
```

`-Payload` is the exe to package; every copy the installers start runs under
the test identifier (the script sets `HANGAR_IDENTIFIER`). `-TauriNsisDir` is
where `tauri build --bundles nsis` left the template it rendered; the test
builds a real Tauri installer from it with the test identity (with Tauri's
makensis and `nsis_tauri_utils.dll`), and the "Tauri-era" `hangar.exe` is a
small windowless stand-in that keeps running. The Tauri app was removed at the
cut-over, so build that template in a checkout from just before it:

```powershell
git worktree add ..\hangar-tauri "$(git log -1 --format=%H --diff-filter=D -- src-tauri/tauri.conf.json)^"
cd ..\hangar-tauri; bun install; bun run tauri build --bundles nsis
```

Without `-TauriNsisDir` the A steps are skipped.

| Step | What it checks |
| --- | --- |
| A1 | Tauri's installer, `/S /D=<custom folder>`: files, entry, remembered folder, shortcuts with the AppUserModelID |
| A2 | The in-app update exactly as `updates.rs` does it (rename the running exe, `/S /UPDATE`), with a WebView2 lock held: exit 0, `hangar.exe` back, the old process left running, folder from the registry, the same 13 values unchanged but `DisplayVersion`/`EstimatedSize`, uninstall.exe replaced, shortcuts untouched, profile left whole, no wait, settings kept |
| A3 | The fallback, `/P /UPDATE /R`, with the Slint app running: Restart Manager closes it, `/R` starts the new one |
| A4 | `/S` reinstall: leftover `hangar.exe.old` and the unlocked profile deleted, shortcuts re-created |
| A5 | `/P` same-version reinstall: takes "uninstall first" (as Tauri's does in passive mode), runs the installed uninstaller in place, then installs |
| A6 | Silent uninstall: folder, entry, Start menu folder, desktop shortcut, profile gone; settings and remembered folder kept (as Tauri's without the checkbox) |
| B1-B2 | Fresh `/S` into the default folder with the profile in use (kept after a 5 s wait), then uninstall |

Result on 2026-11-27, Windows 11 26200: 122 checks, all passed; nothing of the
test install left, and the real Hangar's registry values, shortcuts, files
and data folders identical before and after.

Not covered: the interactive pages (clicking through the installer, the
"Delete the application data" checkbox); that code is Tauri's, unchanged. A
Tauri installer over a Slint install. Code signing (neither installer is
signed today).

Run the test from a shell whose registry and AppData writes are real. Store-
packaged apps can get theirs redirected into a private copy: commands run by
the Claude desktop app's bash tool are (an install from there lands in
`Packages\Claude_*`, invisible to Explorer and Settings), pwsh 7 from the
Store writes through.

## The first Slint release

1. Publish the first Slint release as usual. Installed Tauri copies find it
   through `latest.json` and update with their own code, which is the code
   already shipped: the installer must keep working with exactly `/S /UPDATE`
   and `/P /UPDATE /R`, `uninstall.exe` next to `hangar.exe`, and exit code 0.
2. Keep the asset names and `latest.json`'s fields; Tauri copies parse them.
