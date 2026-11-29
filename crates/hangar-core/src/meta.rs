//! Per-project metadata stored in `<project>/.hangar/project.json`.
//! It is local-only: Hangar adds `/.hangar/` to the repo's `.git/info/exclude`.
//!
//! Also the rules every file Hangar stores follows, so that a newer and an older Hangar can
//! take turns on the same files:
//!
//! - A file's `version` is its format's number (none written means 1).
//! - A new field is not a new format. Each stored struct keeps the fields it doesn't know
//!   ([`Unknown`]) and writes them back, so what a newer Hangar added survives an older one.
//! - A change an older Hangar would misread gets the next number. A Hangar that finds a
//!   higher number than it knows leaves that file alone: it never rewrites it, and says why
//!   ([`newer_format`]).

use crate::error::{io_ctx, msg, AppError, AppResult};
use crate::naming::RepoRef;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const META_DIR: &str = ".hangar";
pub const META_FILE: &str = "project.json";
const EXCLUDE_LINE: &str = "/.hangar/";

/// The fields of a stored struct that this Hangar doesn't know: a newer one wrote them.
/// Kept as read and written back.
pub type Unknown = serde_json::Map<String, serde_json::Value>;

/// The text of a stored file, for a Hangar that knows its format up to `known`.
pub(crate) enum Parsed<T> {
    Ours(T),
    /// Written in this later format: not to be read as ours, and not to be rewritten.
    Newer(u32),
    NotOurs(serde_json::Error),
}

pub(crate) fn parse<T: serde::de::DeserializeOwned>(text: &str, known: u32) -> Parsed<T> {
    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(e) => return Parsed::NotOurs(e),
    };
    let version = value.get("version").and_then(|v| v.as_u64()).unwrap_or(1);
    if version > u64::from(known) {
        return Parsed::Newer(u32::try_from(version).unwrap_or(u32::MAX));
    }
    match serde_json::from_value(value) {
        Ok(ours) => Parsed::Ours(ours),
        Err(e) => Parsed::NotOurs(e),
    }
}

/// Why a file in a later format than this Hangar knows is left alone.
pub(crate) fn newer_format(path: &Path, found: u32, known: u32) -> AppError {
    msg(format!(
        "{} was saved by a newer Hangar (format {found}; this one knows up to {known}), so this one won't change it. Update Hangar.",
        path.display()
    ))
}

/// True the first time it is asked about `path`: for saying once, not at every read, that a
/// file is in a newer format.
pub(crate) fn first_time(path: &Path) -> bool {
    static SAID: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.iter().any(|p| p == path) {
        return false;
    }
    said.push(path.to_path_buf());
    true
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Projects,
    Reference,
    Archive,
}

impl Section {
    pub const ALL: [Section; 3] = [Section::Projects, Section::Reference, Section::Archive];

    pub fn dir_name(self) -> &'static str {
        match self {
            Section::Projects => "Projects",
            Section::Reference => "Reference",
            Section::Archive => ".archive",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Clone,
    New,
    Import,
    Adopted,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteInfo {
    pub host: String,
    pub owner: String,
    pub repo: String,
    pub url: String,
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl From<&RepoRef> for RemoteInfo {
    fn from(r: &RepoRef) -> Self {
        RemoteInfo { host: r.host.clone(), owner: r.owner.clone(), repo: r.repo.clone(), url: r.web_url(), unknown: Unknown::new() }
    }
}

impl RemoteInfo {
    pub fn key(&self) -> String {
        format!("{}/{}/{}", self.host, self.owner, self.repo).to_lowercase()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_from: Option<String>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl Source {
    pub fn new(kind: SourceKind, remote: Option<RemoteInfo>, imported_from: Option<String>) -> Self {
        Source { kind, remote, imported_from, unknown: Unknown::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMeta {
    pub version: u32,
    pub id: String,
    /// Display name. Unset = show `owner/repo` (or the folder name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub section: Section,
    /// Where an archived project came from, so unarchiving puts it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_from: Option<Section>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub categories: Vec<String>,
    pub source: Source,
    pub created_at: DateTime<Utc>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl ProjectMeta {
    /// The format of `project.json` this Hangar writes, and the latest it reads.
    pub const VERSION: u32 = 1;

    pub fn new(section: Section, source: Source, categories: Vec<String>) -> Self {
        ProjectMeta {
            version: Self::VERSION,
            id: uuid::Uuid::new_v4().to_string(),
            name: None,
            section,
            archived_from: None,
            archived_at: None,
            categories,
            source,
            created_at: Utc::now(),
            unknown: Unknown::new(),
        }
    }
}

/// Trimmed display name; empty means "no name".
pub fn clean_name(name: Option<&str>) -> Option<String> {
    name.map(str::trim).filter(|n| !n.is_empty()).map(String::from)
}

pub fn meta_path(project: &Path) -> PathBuf {
    project.join(META_DIR).join(META_FILE)
}

/// A project's metadata; `None` when it has none. A file in a newer format is an error, so
/// that nothing which reads before it writes can replace it.
pub fn read_meta(project: &Path) -> AppResult<Option<ProjectMeta>> {
    let p = meta_path(project);
    match fs::read_to_string(&p) {
        Ok(s) => match parse(&s, ProjectMeta::VERSION) {
            Parsed::Ours(meta) => Ok(Some(meta)),
            Parsed::Newer(found) => Err(newer_format(&p, found, ProjectMeta::VERSION)),
            Parsed::NotOurs(e) => Err(e.into()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_ctx(e, "read", &p)),
    }
}

/// Write via a temp file + rename so a crash never leaves half a JSON file.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| io_ctx(e, "create", dir))?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(value)?).map_err(|e| io_ctx(e, "write", &tmp))?;
    fs::rename(&tmp, path).map_err(|e| io_ctx(e, "save", path))?;
    Ok(())
}

/// A JSON file of Hangar's own, read for a read-change-write.
pub enum Stored<T> {
    /// No such file: nothing has been saved yet.
    Missing,
    Found(T),
    /// It is there but couldn't be opened or read just now (in use, no access). Whatever
    /// it holds is still good: don't write over it.
    Unreadable(std::io::Error),
    /// It was read and isn't what Hangar writes. It has been moved aside (`<name>.bad`, the
    /// path given here) so a save can't destroy what might be recovered from it.
    SetAside(PathBuf),
    /// A newer Hangar saved it, in this later format. It is whole and stays as it is: this
    /// Hangar neither reads it as its own nor writes over it.
    Newer(u32),
}

/// Read one of Hangar's JSON files, in a format up to `known`, telling "not there" from
/// "can't be read" from "not ours" from "a newer Hangar's": only the first means there is
/// nothing to lose by saving over it.
pub fn read_stored<T: serde::de::DeserializeOwned>(path: &Path, known: u32) -> Stored<T> {
    // A file another program has open for a moment (a virus scanner, a backup) is usually
    // free again at once: try a few times before calling it unreadable.
    let mut tries = 0;
    let text = loop {
        match fs::read_to_string(path) {
            Ok(text) => break text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stored::Missing,
            Err(e) if tries == 3 => return Stored::Unreadable(e),
            Err(_) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
    };
    match parse(&text, known) {
        Parsed::Ours(value) => Stored::Found(value),
        Parsed::Newer(found) => Stored::Newer(found),
        Parsed::NotOurs(e) => {
            let aside = path.with_extension("json.bad");
            let _ = fs::remove_file(&aside);
            let kept = fs::rename(path, &aside).is_ok();
            crate::logfile::note(format!(
                "{} isn't a file Hangar wrote ({e}); {}",
                path.display(),
                if kept { format!("kept as {}", aside.display()) } else { "it couldn't be moved aside".into() }
            ));
            Stored::SetAside(aside)
        }
    }
}

pub fn write_meta(project: &Path, meta: &ProjectMeta) -> AppResult<()> {
    write_json_atomic(&meta_path(project), meta)?;
    ensure_git_exclude(project)?;
    Ok(())
}

/// Keep `.hangar/` out of `git status` without committing anything.
/// Works for normal repos, worktrees and submodules (whose `.git` is a file).
pub fn ensure_git_exclude(project: &Path) -> AppResult<()> {
    if !project.join(".git").exists() {
        return Ok(());
    }
    let repo = match git2::Repository::open(project) {
        Ok(r) => r,
        Err(_) => return Ok(()), // broken repo: leave it alone
    };
    let info = repo.commondir().join("info");
    let exclude = info.join("exclude");
    let current = fs::read_to_string(&exclude).unwrap_or_default();
    if current.lines().any(|l| l.trim() == EXCLUDE_LINE) {
        return Ok(());
    }
    fs::create_dir_all(&info).map_err(|e| io_ctx(e, "create", &info))?;
    let mut next = current;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str("# Hangar metadata (local only)\n");
    next.push_str(EXCLUDE_LINE);
    next.push('\n');
    fs::write(&exclude, next).map_err(|e| io_ctx(e, "write", &exclude))?;
    Ok(())
}

/// The `origin` remote (or the first remote) of a repo, parsed into owner/repo.
pub fn detect_remote(project: &Path) -> Option<RepoRef> {
    let repo = git2::Repository::open(project).ok()?;
    let remote = repo.find_remote("origin").ok().or_else(|| {
        let names = repo.remotes().ok()?;
        let first = names.iter().flatten().flatten().next()?.to_string();
        repo.find_remote(&first).ok()
    })?;
    crate::naming::parse_repo_input(remote.url().ok()?)
}
