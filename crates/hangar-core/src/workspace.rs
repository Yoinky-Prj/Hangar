//! A workspace is a folder with `.hangar/workspace.json` plus the three
//! section folders: `Projects`, `Reference` and `.archive`.

use crate::error::{io_ctx, msg, AppResult};
use crate::meta::{self, write_json_atomic, Parsed, ProjectMeta, Section, Source, SourceKind, Stored, Unknown};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const WS_DIR: &str = ".hangar";
const WS_FILE: &str = "workspace.json";
const INDEX_FILE: &str = "index.json";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub name: String,
    pub color: String,
    #[serde(flatten)]
    pub unknown: Unknown,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConfig {
    pub version: u32,
    pub name: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub categories: Vec<Category>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl WorkspaceConfig {
    /// The format of `workspace.json` this Hangar writes, and the latest it reads
    /// (`meta.rs` has the rules).
    pub const VERSION: u32 = 1;
}

/// Backup of every project's metadata, so a deleted-then-recloned repo gets
/// its id, categories and section back.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Index {
    /// The file's format. Files from before this field are 1.
    #[serde(default = "Index::version")]
    pub version: u32,
    #[serde(default)]
    pub projects: BTreeMap<String, IndexEntry>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl Index {
    /// The format of `index.json` this Hangar writes, and the latest it reads.
    pub const VERSION: u32 = 1;

    fn version() -> u32 {
        Self::VERSION
    }
}

impl Default for Index {
    fn default() -> Self {
        Index { version: Self::VERSION, projects: BTreeMap::new(), unknown: Unknown::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IndexEntry {
    /// Path relative to the workspace root, e.g. `Projects/Yoinky-Prj__Main-Web`.
    pub folder: String,
    pub meta: ProjectMeta,
    #[serde(default)]
    pub missing: bool,
    pub updated_at: DateTime<Utc>,
    #[serde(flatten)]
    pub unknown: Unknown,
}

impl IndexEntry {
    /// The entry for a project that is there now.
    fn present(root: &Path, path: &Path, meta: &ProjectMeta, unknown: Unknown) -> Self {
        IndexEntry { folder: rel_folder(root, path), meta: meta.clone(), missing: false, updated_at: Utc::now(), unknown }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FolderInspection {
    pub exists: bool,
    pub is_workspace: bool,
    pub entry_count: usize,
    pub name: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEntry {
    pub folder: String,
    pub path: String,
    pub section: Section,
    pub managed: bool,
    pub is_git: bool,
    pub meta: Option<ProjectMeta>,
    pub modified: Option<DateTime<Utc>>,
}

fn ws_dir(root: &Path) -> PathBuf {
    root.join(WS_DIR)
}

pub fn section_dir(root: &Path, s: Section) -> PathBuf {
    root.join(s.dir_name())
}

/// A clone or an import is built under this name, next to where it will live, and renamed
/// when it is whole ([`place_incoming`]). So a project folder is never half there: if Hangar
/// dies partway, what is left has this name, isn't listed, and goes at the next scan
/// ([`clear_incoming`]). Next to its place rather than under `.hangar`: a section folder can
/// be a link to another drive, and a rename doesn't cross drives.
const INCOMING_PREFIX: &str = ".hangar-incoming-";

/// The name of the folder job `job_id` builds its project in.
pub fn incoming_name(job_id: &str) -> String {
    format!("{INCOMING_PREFIX}{}", crate::naming::sanitize_component(job_id))
}

/// That folder, in `section`.
pub fn incoming_dir(root: &Path, section: Section, job_id: &str) -> PathBuf {
    section_dir(root, section).join(incoming_name(job_id))
}

fn is_incoming(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with(INCOMING_PREFIX)
}

/// Move a finished clone or import from its incoming folder to `dest`. If that can't be done
/// the incoming folder is removed, so nothing half done is left either way.
pub fn place_incoming(incoming: &Path, dest: &Path) -> AppResult<()> {
    let name = || dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if dest.exists() {
        let _ = crate::git::remove_dir_all_force(incoming);
        return Err(msg(format!("\"{}\" was created here meanwhile. Nothing was changed; try again under another name.", name())));
    }
    // A virus scanner or the search indexer may still hold a file it has just seen: Windows
    // then refuses the rename for a moment.
    let mut tries = 0;
    loop {
        match fs::rename(incoming, dest) {
            Ok(()) => return Ok(()),
            Err(_) if tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            Err(e) => {
                let _ = crate::git::remove_dir_all_force(incoming);
                return Err(io_ctx(e, "finish", dest));
            }
        }
    }
}

/// Remove what an interrupted clone or import left in the section folders. `running` says
/// whether a folder name belongs to a job that is still at work (it is then left alone).
pub fn clear_incoming(root: &Path, running: &dyn Fn(&str) -> bool) {
    for s in Section::ALL {
        let Ok(rd) = fs::read_dir(section_dir(root, s)) else { continue };
        for ent in rd.flatten() {
            let name = ent.file_name();
            if is_incoming(&name) && !running(&name.to_string_lossy()) {
                if let Err(e) = crate::git::remove_dir_all_force(&ent.path()) {
                    crate::logfile::note(format!("Couldn't remove the unfinished {}: {e}", ent.path().display()));
                }
            }
        }
    }
}

pub fn is_workspace(root: &Path) -> bool {
    ws_dir(root).join(WS_FILE).is_file()
}

pub fn require_workspace(root: &Path) -> AppResult<()> {
    if is_workspace(root) {
        Ok(())
    } else {
        Err(msg(format!("{} is not a Hangar workspace.", root.display())))
    }
}

pub fn inspect_folder(root: &Path) -> FolderInspection {
    let exists = root.is_dir();
    let entry_count = if exists { fs::read_dir(root).map(|d| d.count()).unwrap_or(0) } else { 0 };
    FolderInspection {
        exists,
        is_workspace: is_workspace(root),
        entry_count,
        name: root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
    }
}

/// One entry of the workspace list: enough to show it without opening it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub path: String,
    /// The workspace's own name, or the folder name if it isn't set up.
    pub name: String,
    pub exists: bool,
    pub is_workspace: bool,
    pub entry_count: usize,
    /// Project folders in Projects, Reference and .archive.
    pub projects: usize,
}

pub fn summarize(path: &str) -> WorkspaceSummary {
    let root = Path::new(path);
    let insp = inspect_folder(root);
    let (name, projects) = if insp.is_workspace {
        let name = load_config(root).ok().map(|c| c.name).filter(|n| !n.trim().is_empty());
        let count = Section::ALL
            .into_iter()
            .map(|s| {
                fs::read_dir(section_dir(root, s))
                    .map(|rd| {
                        rd.flatten()
                            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false) && !is_incoming(&e.file_name()))
                            .count()
                    })
                    .unwrap_or(0)
            })
            .sum();
        (name, count)
    } else {
        (None, 0)
    };
    WorkspaceSummary {
        path: path.to_string(),
        name: name.unwrap_or(insp.name),
        exists: insp.exists,
        is_workspace: insp.is_workspace,
        entry_count: insp.entry_count,
        projects,
    }
}

pub fn load_config(root: &Path) -> AppResult<WorkspaceConfig> {
    require_workspace(root)?;
    let p = ws_dir(root).join(WS_FILE);
    let s = fs::read_to_string(&p).map_err(|e| io_ctx(e, "read", &p))?;
    match meta::parse(&s, WorkspaceConfig::VERSION) {
        Parsed::Ours(cfg) => Ok(cfg),
        // Every change to the workspace's settings loads them first, so none gets to save.
        Parsed::Newer(found) => Err(meta::newer_format(&p, found, WorkspaceConfig::VERSION)),
        Parsed::NotOurs(e) => Err(e.into()),
    }
}

pub fn save_config(root: &Path, cfg: &WorkspaceConfig) -> AppResult<()> {
    write_json_atomic(&ws_dir(root).join(WS_FILE), cfg)
}

/// Create the workspace structure. Existing content is never touched.
pub fn init_workspace(root: &Path) -> AppResult<WorkspaceConfig> {
    fs::create_dir_all(root).map_err(|e| io_ctx(e, "create", root))?;
    for s in Section::ALL {
        let d = section_dir(root, s);
        fs::create_dir_all(&d).map_err(|e| io_ctx(e, "create", &d))?;
    }
    if is_workspace(root) {
        return load_config(root);
    }
    let cfg = WorkspaceConfig {
        version: WorkspaceConfig::VERSION,
        name: root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Workspace".into()),
        created_at: Utc::now(),
        categories: Vec::new(),
        unknown: Unknown::new(),
    };
    save_config(root, &cfg)?;
    write_json_atomic(&ws_dir(root).join(INDEX_FILE), &Index::default())?;
    Ok(cfg)
}

pub fn load_index(root: &Path) -> Index {
    index_to_change(root).unwrap_or_default()
}

/// The index, to change and save again. `None` when the file is there but can't be read
/// right now, or is a newer Hangar's: then it is left as it is (the index only mirrors the
/// projects' own metadata and remembers removed ones, so a missed update costs little;
/// writing an empty one over it would lose those). A file that isn't Hangar's has been moved
/// aside (`index.json.bad`).
fn index_to_change(root: &Path) -> Option<Index> {
    let file = ws_dir(root).join(INDEX_FILE);
    match meta::read_stored(&file, Index::VERSION) {
        Stored::Found(idx) => Some(idx),
        Stored::Missing | Stored::SetAside(_) => Some(Index::default()),
        Stored::Unreadable(_) => None,
        Stored::Newer(found) => {
            if meta::first_time(&file) {
                crate::logfile::note(meta::newer_format(&file, found, Index::VERSION));
            }
            None
        }
    }
}

fn save_index(root: &Path, idx: &Index) -> AppResult<()> {
    write_json_atomic(&ws_dir(root).join(INDEX_FILE), idx)
}

fn rel_folder(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn upsert_index(root: &Path, path: &Path, m: &ProjectMeta) -> AppResult<()> {
    let Some(mut idx) = index_to_change(root) else { return Ok(()) };
    let unknown = idx.projects.remove(&m.id).map(|e| e.unknown).unwrap_or_default();
    idx.projects.insert(m.id.clone(), IndexEntry::present(root, path, m, unknown));
    save_index(root, &idx)
}

/// Write project metadata and mirror it into the workspace index.
pub fn save_project_meta(root: &Path, project: &Path, m: &ProjectMeta) -> AppResult<()> {
    meta::write_meta(project, m)?;
    upsert_index(root, project, m)
}

/// Find metadata of a project that used to be in this workspace (folder now gone)
/// and came from the same remote, so a re-clone can inherit it.
pub fn find_previous(root: &Path, remote_key: &str) -> Option<ProjectMeta> {
    load_index(root)
        .projects
        .into_values()
        .filter(|e| !root.join(&e.folder).exists())
        .filter(|e| e.meta.source.remote.as_ref().map(|r| r.key()) == Some(remote_key.to_string()))
        .max_by_key(|e| e.updated_at)
        .map(|e| e.meta)
}

fn entry_for(path: &Path, section: Section, meta: Option<ProjectMeta>) -> ProjectEntry {
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok().map(DateTime::<Utc>::from);
    ProjectEntry {
        folder: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        path: path.to_string_lossy().to_string(),
        section,
        managed: meta.is_some(),
        is_git: path.join(".git").exists(),
        meta,
        modified,
    }
}

pub fn project_entry(root: &Path, path: &Path) -> AppResult<ProjectEntry> {
    let section = section_of(root, path)?;
    Ok(entry_for(path, section, meta::read_meta(path)?))
}

/// List every folder in the three sections. Metadata whose recorded section
/// disagrees with the folder's real location (moved by hand) is corrected.
pub fn scan(root: &Path) -> AppResult<Vec<ProjectEntry>> {
    require_workspace(root)?;
    let mut out = Vec::new();
    // None: the index can't be read right now, so this scan leaves it alone.
    let mut idx = index_to_change(root);
    let mut seen = std::collections::HashSet::new();
    for s in Section::ALL {
        let dir = section_dir(root, s);
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for ent in rd.flatten() {
            let path = ent.path();
            // Not a project: a clone or import still being built (or what one left).
            if is_incoming(&ent.file_name()) {
                continue;
            }
            if !ent.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let mut m = meta::read_meta(&path).unwrap_or(None);
            if let Some(mm) = m.as_mut() {
                if mm.section != s {
                    if s == Section::Archive && mm.archived_from.is_none() {
                        mm.archived_from = Some(mm.section);
                    }
                    mm.section = s;
                    let _ = meta::write_meta(&path, mm);
                }
                seen.insert(mm.id.clone());
                if let Some(idx) = idx.as_mut() {
                    let unknown = idx.projects.remove(&mm.id).map(|e| e.unknown).unwrap_or_default();
                    idx.projects.insert(mm.id.clone(), IndexEntry::present(root, &path, mm, unknown));
                }
            }
            out.push(entry_for(&path, s, m));
        }
    }
    if let Some(mut idx) = idx {
        for (id, e) in idx.projects.iter_mut() {
            if !seen.contains(id) {
                e.missing = true;
            }
        }
        let _ = save_index(root, &idx);
    }
    out.sort_by(|a, b| a.folder.to_lowercase().cmp(&b.folder.to_lowercase()));
    Ok(out)
}

/// Which section a project path lives in. Rejects anything outside the workspace.
pub fn section_of(root: &Path, path: &Path) -> AppResult<Section> {
    let parent = path.parent().ok_or_else(|| msg("Invalid project path."))?;
    let canon_parent = dunce(parent);
    for s in Section::ALL {
        if dunce(&section_dir(root, s)) == canon_parent {
            return Ok(s);
        }
    }
    Err(msg(format!("{} is not a project folder of this workspace.", path.display())))
}

/// Canonicalize without the `\\?\` prefix so paths compare cleanly on Windows.
fn dunce(p: &Path) -> PathBuf {
    let c = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = c.to_string_lossy();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase())
}

/// Error if a folder with this name exists in any section.
pub fn ensure_name_free(root: &Path, folder: &str) -> AppResult<()> {
    for s in Section::ALL {
        if section_dir(root, s).join(folder).exists() {
            let where_ = if s == Section::Archive { ".archive".to_string() } else { s.dir_name().to_string() };
            return Err(msg(format!("\"{folder}\" already exists in {where_}.")));
        }
    }
    Ok(())
}

pub fn move_project(root: &Path, path: &Path, target: Section) -> AppResult<ProjectEntry> {
    require_workspace(root)?;
    let from = section_of(root, path)?;
    if from == target {
        return project_entry(root, path);
    }
    let folder = path.file_name().ok_or_else(|| msg("Invalid project path."))?;
    let dest = section_dir(root, target).join(folder);
    if dest.exists() {
        return Err(msg(format!("\"{}\" already exists in {}.", folder.to_string_lossy(), target.dir_name())));
    }
    let existing = meta::read_meta(path)?;
    fs::rename(path, &dest).map_err(|e| io_ctx(e, "move", path))?;

    // Moving an unmanaged folder adopts it, so archive can remember its origin.
    let mut m = existing.unwrap_or_else(|| {
        let remote = meta::detect_remote(&dest);
        ProjectMeta::new(
            from,
            Source::new(SourceKind::Adopted, remote.as_ref().map(Into::into), None),
            Vec::new(),
        )
    });
    if target == Section::Archive {
        m.archived_from = Some(from);
        m.archived_at = Some(Utc::now());
    } else {
        m.archived_from = None;
        m.archived_at = None;
    }
    m.section = target;
    save_project_meta(root, &dest, &m)?;
    project_entry(root, &dest)
}

pub fn unarchive(root: &Path, path: &Path) -> AppResult<ProjectEntry> {
    let back = meta::read_meta(path)?.and_then(|m| m.archived_from).unwrap_or(Section::Projects);
    let back = if back == Section::Archive { Section::Projects } else { back };
    move_project(root, path, back)
}

/// Create metadata for a folder that was put into a section by hand.
pub fn adopt(root: &Path, path: &Path) -> AppResult<ProjectEntry> {
    require_workspace(root)?;
    let section = section_of(root, path)?;
    if meta::read_meta(path)?.is_some() {
        return project_entry(root, path);
    }
    let remote = meta::detect_remote(path);
    let prev = remote.as_ref().and_then(|r| find_previous(root, &r.key()));
    let m = match prev {
        Some(mut p) => {
            p.section = section;
            p
        }
        None => ProjectMeta::new(
            section,
            Source::new(SourceKind::Adopted, remote.as_ref().map(Into::into), None),
            Vec::new(),
        ),
    };
    save_project_meta(root, path, &m)?;
    project_entry(root, path)
}

pub fn set_categories(root: &Path, path: &Path, ids: Vec<String>) -> AppResult<ProjectEntry> {
    require_workspace(root)?;
    section_of(root, path)?;
    let mut m = meta::read_meta(path)?.ok_or_else(|| msg("Adopt this folder first, then set its categories."))?;
    m.categories = ids;
    save_project_meta(root, path, &m)?;
    project_entry(root, path)
}

/// Set or clear (empty) a project's display name. The folder is not renamed.
pub fn set_name(root: &Path, path: &Path, name: Option<&str>) -> AppResult<ProjectEntry> {
    require_workspace(root)?;
    section_of(root, path)?;
    let mut m = meta::read_meta(path)?.ok_or_else(|| msg("Adopt this folder first, then name it."))?;
    m.name = meta::clean_name(name);
    save_project_meta(root, path, &m)?;
    project_entry(root, path)
}

pub fn add_category(root: &Path, name: &str, color: &str) -> AppResult<WorkspaceConfig> {
    let mut cfg = load_config(root)?;
    let name = name.trim();
    if name.is_empty() {
        return Err(msg("Category name can't be empty."));
    }
    if cfg.categories.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
        return Err(msg(format!("A category called \"{name}\" already exists.")));
    }
    cfg.categories.push(Category { id: uuid::Uuid::new_v4().to_string(), name: name.into(), color: color.into(), unknown: Unknown::new() });
    save_config(root, &cfg)?;
    Ok(cfg)
}

pub fn update_category(root: &Path, id: &str, name: &str, color: &str) -> AppResult<WorkspaceConfig> {
    let mut cfg = load_config(root)?;
    let name = name.trim();
    if name.is_empty() {
        return Err(msg("Category name can't be empty."));
    }
    if cfg.categories.iter().any(|c| c.id != id && c.name.eq_ignore_ascii_case(name)) {
        return Err(msg(format!("A category called \"{name}\" already exists.")));
    }
    let c = cfg.categories.iter_mut().find(|c| c.id == id).ok_or_else(|| msg("Category not found."))?;
    c.name = name.into();
    c.color = color.into();
    save_config(root, &cfg)?;
    Ok(cfg)
}

/// Delete a category and remove it from every project that uses it.
pub fn delete_category(root: &Path, id: &str) -> AppResult<WorkspaceConfig> {
    let mut cfg = load_config(root)?;
    cfg.categories.retain(|c| c.id != id);
    save_config(root, &cfg)?;
    for e in scan(root)? {
        if let Some(mut m) = e.meta {
            if m.categories.iter().any(|c| c == id) {
                m.categories.retain(|c| c != id);
                save_project_meta(root, Path::new(&e.path), &m)?;
            }
        }
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Workspaces");
        init_workspace(&root).unwrap();
        (t, root)
    }

    #[test]
    fn init_creates_structure_and_keeps_existing_files() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("W");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("keep.txt"), "x").unwrap();
        init_workspace(&root).unwrap();
        assert!(is_workspace(&root));
        for s in Section::ALL {
            assert!(section_dir(&root, s).is_dir());
        }
        assert_eq!(fs::read_to_string(root.join("keep.txt")).unwrap(), "x");
        // Re-init is a no-op that returns the same config.
        let a = load_config(&root).unwrap();
        let b = init_workspace(&root).unwrap();
        assert_eq!(a.created_at, b.created_at);
    }

    #[test]
    fn adopt_archive_unarchive_roundtrip() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Reference).join("thing");
        fs::create_dir_all(&p).unwrap();

        let e = scan(&root).unwrap();
        assert_eq!(e.len(), 1);
        assert!(!e[0].managed);

        let adopted = adopt(&root, &p).unwrap();
        assert!(adopted.managed);

        let archived = move_project(&root, &p, Section::Archive).unwrap();
        assert_eq!(archived.section, Section::Archive);
        let m = archived.meta.unwrap();
        assert_eq!(m.archived_from, Some(Section::Reference));

        let back = unarchive(&root, Path::new(&archived.path)).unwrap();
        assert_eq!(back.section, Section::Reference);
        assert!(back.meta.unwrap().archived_from.is_none());
    }

    #[test]
    fn rejects_paths_outside_workspace() {
        let (t, root) = ws();
        let outside = t.path().join("elsewhere");
        fs::create_dir_all(&outside).unwrap();
        assert!(move_project(&root, &outside, Section::Archive).is_err());
        assert!(adopt(&root, &outside).is_err());
    }

    #[test]
    fn hand_moved_folder_gets_section_fixed() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Projects).join("a");
        fs::create_dir_all(&p).unwrap();
        adopt(&root, &p).unwrap();
        let dest = section_dir(&root, Section::Archive).join("a");
        fs::rename(&p, &dest).unwrap();
        let e = scan(&root).unwrap();
        let m = e[0].meta.as_ref().unwrap();
        assert_eq!(m.section, Section::Archive);
        assert_eq!(m.archived_from, Some(Section::Projects));
    }

    #[test]
    fn display_name_is_set_trimmed_and_cleared() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Projects).join("o__r");
        fs::create_dir_all(&p).unwrap();
        adopt(&root, &p).unwrap();
        let e = set_name(&root, &p, Some("  Discord Bot  ")).unwrap();
        assert_eq!(e.meta.unwrap().name.as_deref(), Some("Discord Bot"));
        assert_eq!(e.folder, "o__r", "folder is not renamed");
        let e = set_name(&root, &p, Some("   ")).unwrap();
        assert!(e.meta.unwrap().name.is_none());
    }

    #[test]
    fn deleting_a_category_removes_it_from_projects() {
        let (_t, root) = ws();
        let cfg = add_category(&root, "Bots", "#f00").unwrap();
        let id = cfg.categories[0].id.clone();
        assert!(add_category(&root, "bots", "#0f0").is_err());
        let p = section_dir(&root, Section::Projects).join("x");
        fs::create_dir_all(&p).unwrap();
        adopt(&root, &p).unwrap();
        set_categories(&root, &p, vec![id.clone()]).unwrap();
        delete_category(&root, &id).unwrap();
        assert!(meta::read_meta(&p).unwrap().unwrap().categories.is_empty());
    }

    fn json(path: &Path) -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    /// Adds `fields` to the JSON object in `path`, as a newer Hangar's save would have.
    fn add_fields(path: &Path, fields: serde_json::Value) {
        let mut v = json(path);
        v.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }

    #[test]
    fn what_a_newer_hangar_added_is_kept_at_every_level() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Projects).join("o__r");
        fs::create_dir_all(&p).unwrap();
        let remote = crate::naming::parse_repo_input("o/r").unwrap();
        let m = ProjectMeta::new(Section::Projects, Source::new(SourceKind::Clone, Some((&remote).into()), None), Vec::new());
        save_project_meta(&root, &p, &m).unwrap();
        add_category(&root, "Bots", "#f00").unwrap();

        // The project's file: a new field at the top, in its source and in the remote.
        let project = meta::meta_path(&p);
        let mut v = json(&project);
        v["pinned"] = true.into();
        v["source"]["via"] = "ssh".into();
        v["source"]["remote"]["defaultBranch"] = "main".into();
        fs::write(&project, v.to_string()).unwrap();
        // The workspace's: at the top and in a category. The index's: at the top and in an entry.
        let config = ws_dir(&root).join(WS_FILE);
        let mut v = json(&config);
        v["layout"] = serde_json::json!({ "sidebar": 240 });
        v["categories"][0]["icon"] = "robot".into();
        fs::write(&config, v.to_string()).unwrap();
        let index = ws_dir(&root).join(INDEX_FILE);
        let mut v = json(&index);
        v["lastScan"] = "2027-01-01T00:00:00Z".into();
        v["projects"][&m.id]["starred"] = true.into();
        fs::write(&index, v.to_string()).unwrap();

        // Everything that rewrites them: a rename, a move, a scan, a category change.
        set_name(&root, &p, Some("Named")).unwrap();
        let moved = move_project(&root, &p, Section::Reference).unwrap();
        scan(&root).unwrap();
        let id = load_config(&root).unwrap().categories[0].id.clone();
        update_category(&root, &id, "Robots", "#0f0").unwrap();
        add_category(&root, "Sites", "#00f").unwrap();

        let v = json(&meta::meta_path(Path::new(&moved.path)));
        assert_eq!(v["name"], "Named");
        assert_eq!(v["pinned"], true);
        assert_eq!(v["source"]["via"], "ssh");
        assert_eq!(v["source"]["remote"]["defaultBranch"], "main");
        let v = json(&config);
        assert_eq!(v["layout"]["sidebar"], 240);
        assert_eq!(v["categories"][0]["name"], "Robots");
        assert_eq!(v["categories"][0]["icon"], "robot");
        let v = json(&index);
        assert_eq!(v["lastScan"], "2027-01-01T00:00:00Z");
        assert_eq!(v["projects"][&m.id]["starred"], true);
        assert_eq!(v["projects"][&m.id]["meta"]["pinned"], true, "the index's copy of the project's file too");
        assert_eq!(v["version"], 1, "an index from before the field gets it");
    }

    #[test]
    fn a_project_file_in_a_newer_format_is_left_alone() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Projects).join("o__r");
        fs::create_dir_all(&p).unwrap();
        adopt(&root, &p).unwrap();
        let project = meta::meta_path(&p);
        add_fields(&project, serde_json::json!({ "version": 2, "section": { "now": "projects" } }));
        let newer = fs::read_to_string(&project).unwrap();

        let e = meta::read_meta(&p).unwrap_err().to_string();
        assert!(e.contains("newer Hangar") && e.contains("format 2"), "{e}");
        // It is still listed (as a folder Hangar has nothing on), and nothing gets to write.
        let listed = scan(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].managed);
        assert!(adopt(&root, &p).is_err());
        assert!(set_name(&root, &p, Some("A")).is_err());
        assert!(set_categories(&root, &p, Vec::new()).is_err());
        assert!(move_project(&root, &p, Section::Archive).is_err());
        assert!(unarchive(&root, &p).is_err());
        assert!(p.is_dir(), "not moved either");
        assert_eq!(fs::read_to_string(&project).unwrap(), newer);
    }

    #[test]
    fn workspace_files_in_a_newer_format_are_left_alone() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Projects).join("o__r");
        fs::create_dir_all(&p).unwrap();
        adopt(&root, &p).unwrap();
        let cfg = add_category(&root, "Bots", "#f00").unwrap();

        let index = ws_dir(&root).join(INDEX_FILE);
        add_fields(&index, serde_json::json!({ "version": 2 }));
        let newer_index = fs::read_to_string(&index).unwrap();
        // What the user asks for still works; the index just isn't kept up.
        assert_eq!(scan(&root).unwrap().len(), 1);
        set_name(&root, &p, Some("A")).unwrap();
        assert!(load_index(&root).projects.is_empty(), "not read as ours");
        assert_eq!(fs::read_to_string(&index).unwrap(), newer_index);

        let config = ws_dir(&root).join(WS_FILE);
        add_fields(&config, serde_json::json!({ "version": 2 }));
        let newer_config = fs::read_to_string(&config).unwrap();
        let e = load_config(&root).unwrap_err().to_string();
        assert!(e.contains("newer Hangar") && e.contains("format 2"), "{e}");
        assert!(add_category(&root, "Sites", "#00f").is_err());
        assert!(update_category(&root, &cfg.categories[0].id, "Robots", "#0f0").is_err());
        assert!(delete_category(&root, &cfg.categories[0].id).is_err());
        assert_eq!(fs::read_to_string(&config).unwrap(), newer_config);
    }

    #[test]
    fn previous_metadata_is_found_after_folder_removed() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Reference).join("o__r");
        fs::create_dir_all(&p).unwrap();
        let remote = crate::naming::parse_repo_input("o/r").unwrap();
        let mut m = ProjectMeta::new(
            Section::Reference,
            Source::new(SourceKind::Clone, Some((&remote).into()), None),
            vec!["cat".into()],
        );
        m.categories = vec!["cat".into()];
        save_project_meta(&root, &p, &m).unwrap();
        assert!(find_previous(&root, &remote.key()).is_none()); // still present
        fs::remove_dir_all(&p).unwrap();
        let prev = find_previous(&root, &remote.key()).unwrap();
        assert_eq!(prev.id, m.id);
        assert_eq!(prev.categories, vec!["cat".to_string()]);
    }

    #[test]
    fn what_a_cut_off_clone_left_is_not_a_project_and_is_cleared() {
        let (_t, root) = ws();
        let stale = incoming_dir(&root, Section::Projects, "job-1");
        let live = incoming_dir(&root, Section::Reference, "job-2");
        for d in [&stale, &live] {
            fs::create_dir_all(d.join("src")).unwrap();
            fs::write(d.join("src/a.txt"), "half").unwrap();
        }
        let real = section_dir(&root, Section::Projects).join("real");
        fs::create_dir_all(&real).unwrap();

        // Neither is listed or counted.
        let listed: Vec<String> = scan(&root).unwrap().into_iter().map(|p| p.folder).collect();
        assert_eq!(listed, vec!["real".to_string()]);
        assert_eq!(summarize(&root.to_string_lossy()).projects, 1);

        // The one whose job is still running stays; the other goes.
        let running = incoming_name("job-2");
        clear_incoming(&root, &|name| name == running);
        assert!(!stale.exists());
        assert!(live.join("src/a.txt").exists());
        assert!(real.exists());
    }

    #[test]
    fn a_finished_clone_is_moved_into_place_or_removed() {
        let (_t, root) = ws();
        let incoming = incoming_dir(&root, Section::Projects, "job");
        fs::create_dir_all(&incoming).unwrap();
        fs::write(incoming.join("a.txt"), "x").unwrap();
        let dest = section_dir(&root, Section::Projects).join("proj");
        place_incoming(&incoming, &dest).unwrap();
        assert_eq!(fs::read_to_string(dest.join("a.txt")).unwrap(), "x");
        assert!(!incoming.exists());

        // Someone made a folder of that name meanwhile: it is left alone, and nothing half
        // done stays behind.
        fs::create_dir_all(&incoming).unwrap();
        let e = place_incoming(&incoming, &dest).unwrap_err();
        assert!(e.to_string().contains("was created here meanwhile"), "{e}");
        assert!(!incoming.exists());
        assert_eq!(fs::read_to_string(dest.join("a.txt")).unwrap(), "x");
    }

    #[test]
    fn a_garbled_index_is_set_aside_and_one_that_cant_be_read_is_left_alone() {
        let (_t, root) = ws();
        let p = section_dir(&root, Section::Projects).join("a");
        fs::create_dir_all(&p).unwrap();
        adopt(&root, &p).unwrap();
        let index = ws_dir(&root).join(INDEX_FILE);

        // Not a file Hangar wrote: kept as index.json.bad, and the scan builds a new one.
        fs::write(&index, "not json").unwrap();
        assert_eq!(scan(&root).unwrap().len(), 1);
        assert_eq!(fs::read_to_string(index.with_extension("json.bad")).unwrap(), "not json");
        assert_eq!(load_index(&root).projects.len(), 1);

        // A folder in its place: reading fails, and not with "not found". Nothing replaces
        // it, and what the user asked for still works.
        fs::remove_file(&index).unwrap();
        fs::create_dir_all(&index).unwrap();
        assert_eq!(scan(&root).unwrap().len(), 1);
        assert_eq!(set_name(&root, &p, Some("A")).unwrap().meta.unwrap().name.as_deref(), Some("A"));
        assert!(index.is_dir());
    }
}
