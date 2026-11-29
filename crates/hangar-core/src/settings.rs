//! App-level settings (not tied to a workspace), stored in the OS config dir
//! (`Paths::settings_file`: `%APPDATA%\io.hangar.desktop\settings.json`).

use crate::error::{io_ctx, AppResult};
use crate::meta::{newer_format, read_stored, write_json_atomic, Stored, Unknown};
use crate::paths::Paths;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// The file's format (`meta.rs` has the rules). Files from before this field are 1.
    #[serde(default = "Settings::version")]
    pub version: u32,
    /// Every workspace the user has added, in the order they were added.
    /// (Older versions kept the last 8 opened as `recentWorkspaces`.)
    #[serde(default, alias = "recentWorkspaces")]
    pub workspaces: Vec<String>,
    #[serde(default)]
    pub last_workspace: Option<String>,
    /// Client ID of the user's own GitHub OAuth App, when they sign in through theirs
    /// instead of Hangar's (`github::CLIENT_ID`).
    #[serde(default)]
    pub github_client_id: Option<String>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl Settings {
    /// The format of `settings.json` this Hangar writes, and the latest it reads.
    pub const VERSION: u32 = 1;

    fn version() -> u32 {
        Self::VERSION
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings { version: Self::VERSION, workspaces: Vec::new(), last_workspace: None, github_client_id: None, unknown: Unknown::new() }
    }
}

/// Windows paths: case-insensitive, either slash, trailing slash ignored.
pub fn same_path(a: &str, b: &str) -> bool {
    let n = |p: &str| p.trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    n(a) == n(b)
}

/// The settings, to show or act on. A file that can't be read right now gives the defaults
/// (nothing is written); use [`load_to_change`] before saving.
pub fn load(paths: &Paths) -> Settings {
    load_to_change(paths).unwrap_or_default()
}

/// The settings, to change and save again. Fails when the file is there but can't be read
/// right now, or is a newer Hangar's: saving the defaults over it would lose the workspace
/// list. A file that isn't Hangar's has been moved aside by then (`settings.json.bad`). The
/// user is told once about either ([`crate::logfile::take_told`]).
pub fn load_to_change(paths: &Paths) -> AppResult<Settings> {
    let file = paths.settings_file()?;
    match read_stored(&file, Settings::VERSION) {
        Stored::Found(s) => Ok(s),
        Stored::Missing => Ok(Settings::default()),
        Stored::Unreadable(e) => Err(io_ctx(e, "read", &file)),
        Stored::Newer(found) => {
            if crate::meta::first_time(&file) {
                crate::logfile::tell(
                    "Hangar's settings were saved by a newer Hangar, so this one starts without them and won't change them. Your workspaces are untouched. Update Hangar to get them back.",
                );
            }
            Err(newer_format(&file, found, Settings::VERSION))
        }
        Stored::SetAside(aside) => {
            let kept = aside.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            crate::logfile::tell(format!(
                "Hangar's settings couldn't be read, so it starts without them. Your workspaces are untouched: add them again. The old file is kept beside it as {kept}."
            ));
            Ok(Settings::default())
        }
    }
}

/// Writes the settings and rewrites the jump list from them (Hangar's own identity only, see
/// `Paths::is_standard`).
pub fn save(paths: &Paths, s: &Settings) -> AppResult<()> {
    write_json_atomic(&paths.settings_file()?, s)?;
    if paths.is_standard() {
        crate::jumplist::refresh(s.workspaces.clone());
    }
    Ok(())
}

/// Add a workspace to the list (at the end, so the list doesn't reshuffle
/// every time you switch) and make it the one opened at startup.
pub fn remember_workspace(paths: &Paths, ws: &str) -> AppResult<Settings> {
    let mut s = load_to_change(paths)?;
    if !s.workspaces.iter().any(|p| same_path(p, ws)) {
        s.workspaces.push(ws.to_string());
    }
    s.last_workspace = Some(ws.to_string());
    save(paths, &s)?;
    Ok(s)
}

/// What a plain start reopens: the workspace the last closed window showed,
/// or the start screen (None).
pub fn set_last_workspace(paths: &Paths, ws: Option<&str>) -> AppResult<()> {
    let mut s = load_to_change(paths)?;
    if s.last_workspace.as_deref() == ws {
        return Ok(());
    }
    s.last_workspace = ws.map(str::to_string);
    save(paths, &s)
}

pub fn forget_workspace(paths: &Paths, ws: &str) -> AppResult<Settings> {
    let mut s = load_to_change(paths)?;
    s.workspaces.retain(|p| !same_path(p, ws));
    if s.last_workspace.as_deref().is_some_and(|l| same_path(l, ws)) {
        s.last_workspace = None;
    }
    save(paths, &s)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_old_recent_list() {
        let s: Settings = serde_json::from_str(r#"{"recentWorkspaces":["D:\\Workspaces"],"lastWorkspace":"D:\\Workspaces"}"#).unwrap();
        assert_eq!(s.workspaces, vec!["D:\\Workspaces".to_string()]);
        let out = serde_json::to_string(&s).unwrap();
        assert!(out.contains("\"workspaces\"") && !out.contains("recentWorkspaces"));
    }

    fn paths() -> (tempfile::TempDir, Paths) {
        let t = tempfile::tempdir().unwrap();
        let paths = Paths::new(t.path().join("config"), "io.hangar.desktop.settings-test");
        (t, paths)
    }

    #[test]
    fn no_file_means_no_settings_and_a_save_creates_it() {
        let (_t, paths) = paths();
        assert!(load(&paths).workspaces.is_empty());
        let s = remember_workspace(&paths, "D:\\Workspaces").unwrap();
        assert_eq!(s.workspaces, vec!["D:\\Workspaces".to_string()]);
        assert_eq!(load(&paths).last_workspace.as_deref(), Some("D:\\Workspaces"));
    }

    #[test]
    fn a_file_that_isnt_ours_is_set_aside_not_overwritten() {
        let (_t, paths) = paths();
        let file = paths.settings_file().unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{ \"workspaces\": [\"D:\\\\Workspaces\"").unwrap();

        assert!(load(&paths).workspaces.is_empty());
        let aside = file.with_extension("json.bad");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{ \"workspaces\": [\"D:\\\\Workspaces\"");
        assert!(!file.exists());
        assert!(crate::logfile::take_told().iter().any(|t| t.contains("settings.json.bad")));

        // From here on it is a first start: saving works, and the copy stays.
        remember_workspace(&paths, "D:\\Other").unwrap();
        assert_eq!(load(&paths).workspaces, vec!["D:\\Other".to_string()]);
        assert!(aside.exists());
    }

    #[test]
    fn a_file_that_cant_be_read_is_never_saved_over() {
        let (_t, paths) = paths();
        let file = paths.settings_file().unwrap();
        // A folder where the file should be: reading it fails, and not with "not found".
        std::fs::create_dir_all(&file).unwrap();

        assert!(load(&paths).workspaces.is_empty());
        assert!(remember_workspace(&paths, "D:\\Workspaces").is_err());
        assert!(set_last_workspace(&paths, Some("D:\\Workspaces")).is_err());
        assert!(forget_workspace(&paths, "D:\\Workspaces").is_err());
        assert!(set_client_id(&paths, "abc").is_err());
        assert!(file.is_dir(), "it must still be there, untouched");
    }

    #[test]
    fn what_a_newer_hangar_added_is_kept() {
        let (_t, paths) = paths();
        let file = paths.settings_file().unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"workspaces":["D:\\One"],"theme":"dark","sidebar":{"width":240}}"#).unwrap();

        remember_workspace(&paths, "D:\\Two").unwrap();
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved["workspaces"], serde_json::json!(["D:\\One", "D:\\Two"]));
        assert_eq!(saved["theme"], "dark");
        assert_eq!(saved["sidebar"]["width"], 240);
        assert_eq!(saved["version"], 1, "a file from before the field gets it");
    }

    #[test]
    fn a_newer_format_is_left_alone() {
        let (_t, paths) = paths();
        let file = paths.settings_file().unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // Format 2, in which this Hangar would misread the list.
        let newer = r#"{"version":2,"workspaces":{"D:\\One":{"pinned":true}}}"#;
        std::fs::write(&file, newer).unwrap();

        assert!(load(&paths).workspaces.is_empty());
        let e = remember_workspace(&paths, "D:\\Two").unwrap_err().to_string();
        assert!(e.contains("newer Hangar") && e.contains("format 2"), "{e}");
        assert!(set_last_workspace(&paths, Some("D:\\Two")).is_err());
        assert!(forget_workspace(&paths, "D:\\One").is_err());
        assert!(set_client_id(&paths, "abc").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
        assert!(!file.with_extension("json.bad").exists(), "it isn't broken, so it isn't moved aside");
    }

    #[test]
    fn same_path_ignores_case_slashes_and_trailing_separator() {
        assert!(same_path("D:\\Workspaces", "d:/workspaces/"));
        assert!(!same_path("D:\\Workspaces", "D:\\Workspaces2"));
    }
}

pub fn set_client_id(paths: &Paths, id: &str) -> AppResult<Settings> {
    let mut s = load_to_change(paths)?;
    let id = id.trim();
    s.github_client_id = if id.is_empty() { None } else { Some(id.to_string()) };
    save(paths, &s)?;
    Ok(s)
}
