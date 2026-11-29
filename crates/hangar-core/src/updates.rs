//! Updates for the installed Hangar: it reads the latest GitHub release's
//! `latest.json` when it starts, whenever it's started again while running,
//! and every hour; when asked, it downloads that release's installer and runs
//! it in update mode. The standalone exe and dev
//! builds never update themselves.
//!
//! `latest.json` is a release file (written when the release is packaged),
//! not the GitHub API: the API allows only 60 requests an hour per IP address
//! without sign-in, which a shared network uses up quickly.
//!
//! An installer runs only if Hangar's update key signed it for the version
//! `latest.json` names ([`signed_by`]): being attached to the latest release
//! isn't enough, so whoever could publish a release still can't run code on
//! installed copies. The key's public half is `update-key.pub`, built in;
//! `packaging/update-key.mjs` makes the key and signs with it.
//!
//! The app owns one [`Updater`] (inside [`crate::Hangar`]): it calls
//! [`finish_update`] first thing at startup, starts [`Updater::watch`] once,
//! and exits the process when [`crate::Hangar::install_update`] succeeds.

use crate::error::{msg, AppResult};
use crate::events::{Event, EventSink};
use base64::Engine as _;
use ed25519_compact::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// `latest.json` of the latest published release; drafts and pre-releases
/// never count. A test build can point this at a local server.
const LATEST: &str = match option_env!("HANGAR_LATEST_RELEASE_URL") {
    Some(u) => u,
    None => "https://github.com/Yoinky-Prj/Hangar/releases/latest/download/latest.json",
};
/// Where an installer may come from: a release of this repository. (A test
/// build that reads `latest.json` from a local server takes the installer
/// from anywhere.)
const DOWNLOADS: Option<&str> = match option_env!("HANGAR_LATEST_RELEASE_URL") {
    Some(_) => None,
    None => Some("https://github.com/Yoinky-Prj/Hangar/releases/download/"),
};
/// The public halves of the keys an update may be signed with, one per line
/// (more than one only while moving to a new key). A test build can name its
/// own.
const KEYS: &str = match option_env!("HANGAR_UPDATE_PUBLIC_KEY") {
    Some(k) => k,
    None => include_str!("../update-key.pub"),
};
/// A signature covers this, the version, a line break, then the installer's
/// bytes: with the version in it, an old installer can't be offered again as
/// a newer release. `packaging/update-key.mjs` builds the same bytes.
const SIGNED_PREFIX: &str = "hangar-update\n";
const RECHECK: Duration = Duration::from_secs(60 * 60);
/// After a failed check (offline, say), try again sooner.
const RETRY: Duration = Duration::from_secs(10 * 60);

/// This build's release notes and publish date. They are set when a release is
/// built, so About can show them offline; a local build has none.
const NOTES: Option<&str> = option_env!("HANGAR_RELEASE_NOTES");
const RELEASED: Option<&str> = option_env!("HANGAR_RELEASE_DATE");

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

/// `latest.json`, as packaging/build-release.ps1 writes it.
#[derive(Deserialize)]
struct Latest {
    version: String,
    notes: Option<String>,
    pub_date: Option<String>,
    /// The installer.
    url: String,
    size: u64,
    /// The update key's signature of this version of the installer, in
    /// base64. Releases from before updates were signed have none.
    signature: Option<String>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    /// The release's notes (Markdown as written on GitHub).
    pub notes: Option<String>,
    pub date: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Pending {
    info: UpdateInfo,
    url: String,
    size: u64,
    signature: Signature,
}

/// The update checker's state: the running version and the newer release
/// found last, if any.
pub struct Updater {
    http: reqwest::Client,
    /// The running version (the app's Cargo version, which a release's build
    /// sets from its tag).
    current: String,
    pending: Mutex<Option<Pending>>,
    /// Wakes the checker before its timer runs out.
    wake: Mutex<Option<mpsc::Sender<()>>>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current: String,
    pub current_notes: Option<String>,
    pub current_date: Option<String>,
    /// Installed with the installer, so it can update itself.
    pub installed: bool,
    pub available: Option<UpdateInfo>,
}

/// The installer puts uninstall.exe next to hangar.exe; the standalone exe
/// has none.
pub fn installed() -> bool {
    !cfg!(debug_assertions)
        && std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("uninstall.exe").is_file())).unwrap_or(false)
}

/// Where the downloaded installer goes; cleared before each download and at start.
fn download_dir() -> PathBuf {
    std::env::temp_dir().join("Hangar-update")
}

/// The release, if it's newer than `current`. A newer one that could never be
/// installed is an error, said before anything is downloaded: its installer
/// has no signature, or isn't in a place releases come from (`downloads`).
fn newer(latest: &Latest, current: &str, downloads: Option<&str>) -> AppResult<Option<Pending>> {
    let Ok(version) = semver::Version::parse(latest.version.trim_start_matches('v')) else { return Ok(None) };
    match semver::Version::parse(current) {
        Ok(current) if version > current => {}
        _ => return Ok(None),
    }
    let cant = |why: &str| msg(format!("Hangar {version} is out, but {why}, so Hangar won't install it. Nothing was downloaded."));
    let Some(signature) = latest.signature.as_deref().and_then(parse_signature) else {
        return Err(cant("its update isn't signed"));
    };
    if downloads.is_some_and(|from| !latest.url.starts_with(from)) {
        return Err(cant("its installer isn't among Hangar's releases"));
    }
    Ok(Some(Pending {
        info: UpdateInfo {
            version: version.to_string(),
            notes: latest.notes.clone().filter(|n| !n.trim().is_empty()),
            date: latest.pub_date.clone(),
        },
        url: latest.url.clone(),
        size: latest.size,
        signature,
    }))
}

/// A signature as `latest.json` holds it.
fn parse_signature(text: &str) -> Option<Signature> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()?;
    Signature::from_slice(&bytes).ok()
}

/// The keys in a public key file: one per line, in base64; `#` starts a comment.
fn parse_keys(text: &str) -> Vec<PublicKey> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| PublicKey::from_slice(&base64::engine::general_purpose::STANDARD.decode(l).ok()?).ok())
        .collect()
}

/// Whether one of `keys` signed `installer` as `version`.
fn signed_by(keys: &[PublicKey], version: &str, installer: &Path, signature: &Signature) -> AppResult<bool> {
    let mut chunk = vec![0u8; 64 * 1024];
    for key in keys {
        let Ok(mut signed) = key.verify_incremental(signature) else { continue };
        signed.absorb(SIGNED_PREFIX);
        signed.absorb(version);
        signed.absorb("\n");
        let mut file = std::fs::File::open(installer)?;
        loop {
            let n = file.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            signed.absorb(&chunk[..n]);
        }
        if signed.verify().is_ok() {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Updater {
    pub fn new(current_version: impl Into<String>) -> Self {
        Updater {
            http: crate::github::client(),
            current: current_version.into(),
            pending: Mutex::new(None),
            wake: Mutex::new(None),
        }
    }

    fn pending(&self) -> MutexGuard<'_, Option<Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn pending_update(&self) -> Option<Pending> {
        self.pending().clone()
    }

    pub fn current_version(&self) -> &str {
        &self.current
    }

    pub fn status(&self) -> UpdateStatus {
        UpdateStatus {
            current: self.current.clone(),
            current_notes: non_empty(NOTES),
            current_date: non_empty(RELEASED),
            installed: installed(),
            available: self.pending().as_ref().map(|p| p.info.clone()),
        }
    }

    /// Reads `latest.json` and remembers the release if it's newer.
    pub async fn check(&self) -> AppResult<Option<UpdateInfo>> {
        let res = self.http.get(LATEST).send().await?;
        // No release yet, or the newest one is still building (its files come
        // some minutes after it's published): nothing to update to.
        let found = if res.status() == reqwest::StatusCode::NOT_FOUND {
            None
        } else {
            let latest: Latest = res.error_for_status()?.json().await?;
            match newer(&latest, &self.current, DOWNLOADS) {
                Ok(found) => found,
                Err(e) => {
                    *self.pending() = None;
                    return Err(e);
                }
            }
        };
        let info = found.as_ref().map(|p| p.info.clone());
        *self.pending() = found;
        Ok(info)
    }

    /// Checks now, then every hour (or sooner after a failure, or when woken by
    /// `check_now`) on a thread of its own; `events` hears about each new
    /// version once. Does nothing unless Hangar is installed. `rt` is the tokio
    /// runtime the checks run on (Tauri: `tauri::async_runtime::handle()`).
    pub fn watch(self: &Arc<Self>, rt: tokio::runtime::Handle, events: Arc<dyn EventSink>) {
        if !installed() {
            return;
        }
        // The installer of the update that just ran.
        let _ = std::fs::remove_dir_all(download_dir());
        let (wake, woken) = mpsc::channel();
        *self.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(wake);
        let me = self.clone();
        std::thread::spawn(move || {
            let mut told: Option<UpdateInfo> = None;
            // The failure logged last: an hour offline is one line, not six.
            let mut failed: Option<String> = None;
            loop {
                let wait = match rt.block_on(me.check()) {
                    Ok(found) => {
                        failed = None;
                        if let Some(found) = found {
                            if told.as_ref() != Some(&found) {
                                events.emit(Event::UpdateAvailable(found.clone()));
                                told = Some(found);
                            }
                        }
                        RECHECK
                    }
                    Err(e) => {
                        let e = e.to_string();
                        if failed.as_deref() != Some(e.as_str()) {
                            crate::logfile::note(format!("Couldn't check for updates: {e}"));
                            failed = Some(e);
                        }
                        RETRY
                    }
                };
                match woken.recv_timeout(wait) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => while woken.try_recv().is_ok() {},
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
    }

    /// Hangar was started again while it was already running (it keeps one
    /// process for all its windows): check now rather than at the next hour.
    pub fn check_now(&self) {
        if let Some(wake) = self.wake.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = wake.send(());
        }
    }

    /// Downloads the installer (progress goes out as `UpdateProgress`), saving
    /// it to a fixed name in the temp folder, and checks its signature: what
    /// comes back is safe to run.
    pub(crate) async fn download(&self, p: &Pending, events: &dyn EventSink) -> AppResult<PathBuf> {
        self.download_to(&download_dir(), p, events, &parse_keys(KEYS)).await
    }

    async fn download_to(&self, dir: &Path, p: &Pending, events: &dyn EventSink, keys: &[PublicKey]) -> AppResult<PathBuf> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)?;
        let path = dir.join("Hangar-setup.exe");

        let mut res = self.http.get(&p.url).send().await?.error_for_status()?;
        let total = res.content_length().filter(|n| *n > 0).unwrap_or(p.size);
        let mut out = std::fs::File::create(&path)?;
        let mut done: u64 = 0;
        while let Some(chunk) = res.chunk().await? {
            done += chunk.len() as u64;
            // More than the release said: not its installer, so don't fill the disk with it.
            if done > p.size {
                break;
            }
            out.write_all(&chunk)?;
            events.emit(Event::UpdateProgress { done, total });
        }
        out.flush()?;
        drop(out);
        let refused = if done < p.size {
            Some(format!("The download stopped partway ({done} of {} bytes). Try again.", p.size))
        } else if done > p.size || !signed_by(keys, &p.info.version, &path, &p.signature)? {
            crate::logfile::note(format!("The installer for {} at {} isn't the one Hangar's update key signed.", p.info.version, p.url));
            Some(format!(
                "The download isn't the Hangar {} that was signed, so it wasn't installed. Hangar is unchanged.",
                p.info.version
            ))
        } else {
            None
        };
        if let Some(why) = refused {
            let _ = std::fs::remove_file(&path);
            return Err(msg(why));
        }
        Ok(path)
    }
}

/// A successful install: the installer runs (or ran) and Hangar must exit at
/// once, like closing the last window but without letting each window's
/// close overwrite the workspace remembered for the restart.
#[must_use = "exit the process now: the update is being installed"]
#[derive(Debug)]
pub struct ExitForUpdate;

/// Installs the downloaded update while Hangar stays open, so the update
/// shows in Hangar's own dialog instead of the installer's window: a running
/// exe can't be overwritten but can be renamed, so this one moves aside, the
/// installer runs silently, and the new version starts once this process has
/// exited.
pub(crate) async fn run_installer(setup: &Path, events: &dyn EventSink) -> AppResult<ExitForUpdate> {
    let exe = std::env::current_exe()?;
    let aside = old_exe(&exe);
    let _ = std::fs::remove_file(&aside);
    if std::fs::rename(&exe, &aside).is_err() {
        // Can't move it (no write access to the folder?): let the installer
        // close Hangar and show its own progress window instead.
        std::process::Command::new(setup)
            .args(["/P", "/UPDATE", "/R"])
            .spawn()
            .map_err(|e| msg(format!("Couldn't start the installer: {e}")))?;
        return Ok(ExitForUpdate);
    }

    events.emit(Event::UpdateInstalling);
    // /S: no window. /UPDATE: keeps the shortcuts as the user chose them.
    // No /R: this process starts the new version itself once the installer
    // is done (the installer can't see the renamed exe, so it leaves this
    // process running); with /R as well, Hangar would start twice.
    let run = {
        let setup = setup.to_path_buf();
        tokio::task::spawn_blocking(move || std::process::Command::new(setup).args(["/S", "/UPDATE"]).status()).await
    };
    let installed_ok = matches!(run, Ok(Ok(ref status)) if status.success()) && exe.is_file();
    if !installed_ok {
        if !exe.is_file() {
            let _ = std::fs::rename(&aside, &exe);
        }
        let why = match run {
            Ok(Ok(status)) => format!("the installer stopped with code {}", status.code().unwrap_or(-1)),
            Ok(Err(e)) => format!("the installer couldn't start: {e}"),
            Err(e) => e.to_string(),
        };
        return Err(msg(format!("The update couldn't be installed ({why}). Hangar is unchanged.")));
    }

    let next = std::process::Command::new(&exe)
        .args(["--after-update", &std::process::id().to_string()])
        .spawn()
        .map_err(|e| msg(format!("The update is installed, but the new version didn't start ({e}). Start Hangar again.")))?;
    // Hangar is in front right now; without this, Windows keeps the new
    // version's window behind whatever gets focus once this one is gone.
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(next.id());
    }
    #[cfg(not(windows))]
    let _ = next;
    Ok(ExitForUpdate)
}

/// Where the running exe moves during an update.
fn old_exe(exe: &std::path::Path) -> PathBuf {
    exe.with_extension("exe.old")
}

/// Started by the previous version at the end of an update
/// (`--after-update <pid>`): wait for it to exit, since it still holds the
/// single-instance lock, then delete its exe. Call before the app is built.
pub fn finish_update() {
    let args: Vec<String> = std::env::args().collect();
    let Some(i) = args.iter().position(|a| a == "--after-update") else { return };
    if let Some(pid) = args.get(i + 1).and_then(|p| p.parse::<u32>().ok()) {
        wait_for_exit(pid, Duration::from_secs(15));
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_exe(&exe));
    }
}

#[cfg(windows)]
fn wait_for_exit(pid: u32, limit: Duration) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        // Already gone if it can't be opened.
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, limit.as_millis() as u32);
            let _ = CloseHandle(h);
        }
    }
}

#[cfg(not(windows))]
fn wait_for_exit(_pid: u32, _limit: Duration) {}

#[cfg(test)]
mod tests {
    use super::*;

    use ed25519_compact::{KeyPair, Seed};

    /// The tests' signing key: the one made from 32 sevens, so anyone can make it again
    /// (`the_script_signs_what_the_app_checks` has it as the script takes it).
    fn test_key() -> KeyPair {
        KeyPair::from_seed(Seed::new([7; 32]))
    }

    fn sign(key: &KeyPair, version: &str, installer: &[u8]) -> Signature {
        let mut signed = format!("{SIGNED_PREFIX}{version}\n").into_bytes();
        signed.extend_from_slice(installer);
        key.sk.sign(signed, None)
    }

    fn base64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    /// Parses `latest.json` as build-release.ps1 writes it.
    fn latest(version: &str) -> Latest {
        serde_json::from_value(serde_json::json!({
            "version": version,
            "notes": "Notes",
            "pub_date": "2026-11-27T10:00:00Z",
            "url": format!("https://example.test/Hangar_{version}_x64-setup.exe"),
            "size": 42,
            "signature": base64(&sign(&test_key(), version, b"installer")[..])
        }))
        .expect("latest.json")
    }

    fn offered(latest: &Latest, current: &str) -> Option<Pending> {
        newer(latest, current, None).expect("a release that can be installed")
    }

    #[test]
    fn offers_only_a_newer_release() {
        let p = offered(&latest("0.2.0"), "0.1.0").expect("newer");
        assert_eq!(p.info.version, "0.2.0");
        assert_eq!(p.info.notes.as_deref(), Some("Notes"));
        assert_eq!(p.info.date.as_deref(), Some("2026-11-27T10:00:00Z"));
        assert_eq!(p.url, "https://example.test/Hangar_0.2.0_x64-setup.exe");
        assert_eq!(p.size, 42);

        assert!(offered(&latest("0.1.0"), "0.1.0").is_none(), "same version");
        assert!(offered(&latest("0.0.9"), "0.1.0").is_none(), "older");
        assert!(offered(&latest("0.10.0"), "0.9.0").is_some(), "numeric, not text, order");
        assert!(offered(&latest("v0.2.0"), "0.1.0").is_some(), "a leading v is fine");
        assert!(offered(&latest("soon"), "0.1.0").is_none(), "not a version");
    }

    #[test]
    fn a_newer_release_must_be_signed_and_among_the_releases() {
        let releases = Some("https://example.test/");
        assert!(newer(&latest("0.2.0"), "0.1.0", releases).unwrap().is_some());

        // No signature, or something that can't be one: an error, before any download.
        let mut unsigned = latest("0.2.0");
        unsigned.signature = None;
        let e = newer(&unsigned, "0.1.0", releases).err().expect("refused").to_string();
        assert!(e.contains("0.2.0") && e.contains("isn't signed"), "{e}");
        unsigned.signature = Some("c2lnbmVk".into());
        assert!(newer(&unsigned, "0.1.0", releases).is_err(), "too short to be a signature");
        // An unsigned release that isn't newer is every release from before signing: no error.
        assert!(newer(&unsigned, "0.2.0", releases).unwrap().is_none());

        let mut elsewhere = latest("0.2.0");
        elsewhere.url = "https://example.test.evil.test/Hangar_0.2.0_x64-setup.exe".into();
        let e = newer(&elsewhere, "0.1.0", releases).err().expect("refused").to_string();
        assert!(e.contains("isn't among Hangar's releases"), "{e}");
        assert!(newer(&elsewhere, "0.1.0", None).unwrap().is_some(), "a test build takes any address");
    }

    #[test]
    fn only_the_signed_installer_of_that_version_passes() {
        let dir = tempfile::tempdir().unwrap();
        let installer = dir.path().join("setup.exe");
        // Longer than one read, so the pieces are joined right.
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&installer, &bytes).unwrap();
        let key = test_key();
        let other = KeyPair::from_seed(Seed::new([8; 32]));
        let signature = sign(&key, "1.2.3", &bytes);

        assert!(signed_by(&[key.pk], "1.2.3", &installer, &signature).unwrap());
        assert!(signed_by(&[other.pk, key.pk], "1.2.3", &installer, &signature).unwrap(), "any accepted key");
        assert!(!signed_by(&[key.pk], "1.2.4", &installer, &signature).unwrap(), "signed as another version");
        assert!(!signed_by(&[other.pk], "1.2.3", &installer, &signature).unwrap(), "another key");
        assert!(!signed_by(&[], "1.2.3", &installer, &signature).unwrap(), "no key");

        let mut changed = bytes.clone();
        changed[150_000] ^= 1;
        std::fs::write(&installer, &changed).unwrap();
        assert!(!signed_by(&[key.pk], "1.2.3", &installer, &signature).unwrap(), "one bit changed");
    }

    /// `packaging/update-key.mjs sign 1.2.3 <file>` printed this for a file holding
    /// "not really an installer", with HANGAR_UPDATE_KEY set to the test key
    /// (MC4CAQAwBQYDK2VwBCIEIAcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH). If the script
    /// and the app ever built different bytes, every release would be refused.
    #[test]
    fn the_script_signs_what_the_app_checks() {
        const PUBLIC: &str = "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=";
        const SIGNATURE: &str = "roJ8Cqk6Sk1lmDf89n9fkNFHy4OypSjfdaVIF3tUgvTGHSyBcr/oJ9j7TlhVyfLhvcqbRm+k6Cwxg1ZALiQzDA==";
        assert_eq!(base64(&test_key().pk[..]), PUBLIC, "the script and the app write a public key the same way");

        let dir = tempfile::tempdir().unwrap();
        let installer = dir.path().join("setup.exe");
        std::fs::write(&installer, "not really an installer").unwrap();
        let keys = parse_keys(&format!("# a comment\n\n  {PUBLIC}  \n"));
        assert_eq!(keys.len(), 1);
        assert!(signed_by(&keys, "1.2.3", &installer, &parse_signature(SIGNATURE).unwrap()).unwrap());
    }

    #[test]
    fn an_update_key_is_built_in() {
        let lines = KEYS.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).count();
        assert!(lines >= 1, "update-key.pub has no key: no update could ever be installed");
        assert_eq!(parse_keys(KEYS).len(), lines, "a line of update-key.pub isn't a key");
    }

    /// A local server that answers every request with `body`.
    fn serve(body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://{address}/Hangar-setup.exe")
    }

    #[test]
    fn a_download_is_kept_only_if_it_is_what_was_signed() {
        let key = test_key();
        let installer = b"the installer".to_vec();
        let updater = Updater {
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            current: "0.1.0".into(),
            pending: Mutex::new(None),
            wake: Mutex::new(None),
        };
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("update");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let quiet = |_: Event| {};
        let pending = |served: &[u8], size: usize, version: &str| Pending {
            info: UpdateInfo { version: version.into(), notes: None, date: None },
            url: serve(served.to_vec()),
            size: size as u64,
            signature: sign(&key, "0.2.0", &installer),
        };

        let good = pending(&installer, installer.len(), "0.2.0");
        let path = rt.block_on(updater.download_to(&dir, &good, &quiet, &[key.pk])).expect("the signed installer");
        assert_eq!(std::fs::read(&path).unwrap(), installer);

        // Each of these leaves no file behind to run.
        let refused = |p: Pending, keys: &[PublicKey]| {
            let e = rt.block_on(updater.download_to(&dir, &p, &quiet, keys)).err().expect("refused").to_string();
            assert!(!dir.join("Hangar-setup.exe").exists(), "the refused download was kept");
            e
        };
        let e = refused(pending(b"the imposter!", installer.len(), "0.2.0"), &[key.pk]);
        assert!(e.contains("isn't the Hangar 0.2.0 that was signed"), "{e}");
        refused(pending(&installer, installer.len(), "0.3.0"), &[key.pk]);
        refused(pending(&installer, installer.len(), "0.2.0"), &[]);
        let e = refused(pending(b"the installer and then some", installer.len(), "0.2.0"), &[key.pk]);
        assert!(e.contains("isn't the Hangar 0.2.0 that was signed"), "longer than the release said: {e}");
        let e = refused(pending(&installer, installer.len() + 5, "0.2.0"), &[key.pk]);
        assert!(e.contains("stopped partway"), "{e}");
    }

    #[test]
    fn running_exe_moves_next_to_itself() {
        let p = old_exe(std::path::Path::new(r"D:\Apps\Hangar\hangar.exe"));
        assert_eq!(p, std::path::Path::new(r"D:\Apps\Hangar\hangar.exe.old"));
    }

    #[test]
    fn notes_and_date_are_optional() {
        let mut l: Latest = serde_json::from_str(r#"{"version":"0.2.0","url":"https://example.test/x.exe","size":1}"#).expect("parse");
        assert!(l.signature.is_none());
        l.signature = latest("0.2.0").signature;
        let p = offered(&l, "0.1.0").expect("newer");
        assert!(p.info.notes.is_none() && p.info.date.is_none());
    }

    #[test]
    fn status_reports_the_running_version() {
        let u = Updater::new("1.2.3");
        let s = u.status();
        assert_eq!(s.current, "1.2.3");
        assert!(s.available.is_none());
        assert!(!s.installed, "test builds are never installed");
        let json = serde_json::to_value(&s).unwrap();
        for key in ["current", "currentNotes", "currentDate", "installed", "available"] {
            assert!(json.get(key).is_some(), "{key} in {json}");
        }
    }
}
