//! Where Hangar keeps its own data: the config folder (`settings.json` and the
//! `git/` config that turns on long paths) and the credential-store entry that
//! holds the GitHub sign-in.
//!
//! [`Paths::standard`] is what the Tauri app has always used:
//! `%APPDATA%\io.hangar.desktop` (Tauri's `app_config_dir()`, which is
//! `dirs::config_dir()` joined with the app identifier) and the credential
//! service `io.hangar.desktop`.

use crate::error::{msg, AppResult};
use std::path::{Path, PathBuf};

/// The app identifier: the Tauri app's (its tauri.conf.json `identifier`), kept so the installed
/// version's settings, sign-in, single-instance lock and taskbar identity carry over.
pub const IDENTIFIER: &str = "io.hangar.desktop";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    /// `None` when the OS has no config folder (Tauri's "unknown path").
    config_dir: Option<PathBuf>,
    credential_service: String,
}

impl Paths {
    /// The installed app's folders and sign-in.
    pub fn standard() -> Self {
        Self::for_identifier(IDENTIFIER)
    }

    /// The folders Tauri gives an app with this identifier, and a credential
    /// entry of the same name. A different identifier keeps a test build's
    /// settings and sign-in apart from the real app's.
    pub fn for_identifier(identifier: &str) -> Self {
        Paths { config_dir: dirs::config_dir().map(|d| d.join(identifier)), credential_service: identifier.to_string() }
    }

    /// Any folder and credential service (tests, a portable setup).
    pub fn new(config_dir: impl Into<PathBuf>, credential_service: impl Into<String>) -> Self {
        Paths { config_dir: Some(config_dir.into()), credential_service: credential_service.into() }
    }

    pub fn config_dir(&self) -> Option<&Path> {
        self.config_dir.as_deref()
    }

    /// `<config>\settings.json`.
    pub fn settings_file(&self) -> AppResult<PathBuf> {
        self.config_dir.as_ref().map(|d| d.join("settings.json")).ok_or_else(|| msg("No config folder: unknown path"))
    }

    /// `<config>\git`, libgit2's "XDG" config level (see `git::enable_long_paths`).
    pub fn git_config_dir(&self) -> Option<PathBuf> {
        self.config_dir.as_ref().map(|d| d.join("git"))
    }

    /// The service name of the credential-store entry for the GitHub token.
    pub fn credential_service(&self) -> &str {
        &self.credential_service
    }

    /// Hangar's own identity, not a test or development one. Only it rewrites the taskbar
    /// jump list: that belongs to the app ID (`jumplist::APP_ID`), which a test identifier
    /// doesn't change, so a release build run under a test identifier would otherwise
    /// replace the installed Hangar's list.
    pub fn is_standard(&self) -> bool {
        self.credential_service == IDENTIFIER
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_is_the_tauri_app_config_dir() {
        let p = Paths::standard();
        let expected = dirs::config_dir().unwrap().join("io.hangar.desktop");
        assert_eq!(p.config_dir(), Some(expected.as_path()));
        assert_eq!(p.settings_file().unwrap(), expected.join("settings.json"));
        assert_eq!(p.git_config_dir().unwrap(), expected.join("git"));
        assert_eq!(p.credential_service(), crate::github::SERVICE);
        assert!(p.is_standard());
        assert!(!Paths::for_identifier("io.hangar.desktop.test").is_standard());
        #[cfg(windows)]
        if let Some(appdata) = std::env::var_os("APPDATA") {
            assert_eq!(expected, PathBuf::from(appdata).join("io.hangar.desktop"));
        }
    }
}
