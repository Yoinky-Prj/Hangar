//! What the Tauri version left behind that this one cleans up (packaging/README.md).

use std::path::PathBuf;
use std::time::Duration;

/// The Tauri version kept a WebView2 profile, browser caches only, in
/// `%LOCALAPPDATA%\<identifier>\EBWebView`. Deletes it, then that folder if it's left empty.
/// A running WebView2 holds `EBWebView\lockfile` without delete sharing: while it can't be
/// deleted (the old version's WebView2 is still closing after an in-app update, or a Tauri
/// portable copy runs), wait, and give up after 30 s, leaving it for the next start.
/// Blocks: run it on a background thread, after `updates::finish_update()`.
pub fn remove_webview2_data(identifier: &str) {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return };
    let dir = local.join(identifier);
    let profile = dir.join("EBWebView");
    for _ in 0..30 {
        if !profile.exists() {
            return;
        }
        match std::fs::remove_file(profile.join("lockfile")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_secs(1)),
            _ => {
                let _ = std::fs::remove_dir_all(&profile);
                let _ = std::fs::remove_dir(&dir); // only if empty
                return;
            }
        }
    }
}
