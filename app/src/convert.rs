//! hangar-core's Rust structs -> the Slint structs of `ui/api/types.slint`, plus the helpers
//! of `src/util.ts` that every area needs (titles, relative times, short paths).
//!
//! The Slint side has no null: see the mapping at the top of `ui/api/types.slint`.
//! Owned by the foundation; areas convert their own view models in their own modules.

use hangar_core as core;
use slint::{Color, Image, ModelRc, SharedString, VecModel};

use crate::ui;

/// `Vec<T>` -> a Slint array.
pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// `[String]` -> `[string]`.
pub fn strings(v: &[String]) -> ModelRc<SharedString> {
    model(v.iter().map(SharedString::from).collect())
}

fn opt(s: &Option<String>) -> SharedString {
    s.as_deref().unwrap_or("").into()
}

fn date(d: &Option<core_dates::Utc>) -> SharedString {
    d.as_ref().map(|d| d.to_rfc3339()).unwrap_or_default().into()
}

/// DateTime<Utc> without naming chrono here.
mod core_dates {
    pub type Utc = chrono::DateTime<chrono::Utc>;
}

fn num(n: Option<u32>) -> i32 {
    n.map(|n| n as i32).unwrap_or(-1)
}

// ---------------------------------------------------------------- util.ts

/// "#rrggbb" (or "#rgb") -> a colour; anything else is the accent blue.
pub fn hex_color(hex: &str) -> Color {
    let h = hex.trim().trim_start_matches('#');
    let p = |s: &str| u8::from_str_radix(s, 16).ok();
    let rgb = match h.len() {
        // Not hex digits anyway, and slicing by bytes would cut a character in two (a panic).
        _ if !h.is_ascii() => (None, None, None),
        6 => (p(&h[0..2]), p(&h[2..4]), p(&h[4..6])),
        3 => (p(&h[0..1].repeat(2)), p(&h[1..2].repeat(2)), p(&h[2..3].repeat(2))),
        _ => (None, None, None),
    };
    match rgb {
        (Some(r), Some(g), Some(b)) => Color::from_rgb_u8(r, g, b),
        _ => Color::from_rgb_u8(0x25, 0x63, 0xeb),
    }
}

/// util.ts relTime: "just now", "5 min ago", "3 h ago", "2 d ago", "4 mo ago", "1 y ago".
pub fn rel_time(iso: &str) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(iso) else { return String::new() };
    let s = (chrono::Utc::now().timestamp_millis() - t.timestamp_millis()) as f64 / 1000.0;
    let s = s.round();
    if s < 60.0 {
        return "just now".into();
    }
    let m = (s / 60.0).round();
    if m < 60.0 {
        return format!("{m} min ago");
    }
    let h = (m / 60.0).round();
    if h < 24.0 {
        return format!("{h} h ago");
    }
    let d = (h / 24.0).round();
    if d < 30.0 {
        return format!("{d} d ago");
    }
    let mo = (d / 30.0).round();
    if mo < 12.0 {
        return format!("{mo} mo ago");
    }
    format!("{} y ago", (mo / 12.0).round())
}

/// util.ts untilTime: "in 7 h", "in 3 d" for a time in the future ("now" when due).
pub fn until_time(iso: &str) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(iso) else { return String::new() };
    let s = ((t.timestamp_millis() - chrono::Utc::now().timestamp_millis()) as f64 / 1000.0).round();
    if s <= 60.0 {
        return "now".into();
    }
    let m = (s / 60.0).round();
    if m < 60.0 {
        return format!("in {m} min");
    }
    let h = (m / 60.0).round();
    if h < 48.0 {
        return format!("in {h} h");
    }
    format!("in {} d", (h / 24.0).round())
}

/// util.ts shortPath: long paths keep the drive and the last folders (`C:\…\Workspaces\Main`).
pub fn short_path(p: &str, max: usize) -> String {
    if p.chars().count() <= max {
        return p.to_string();
    }
    let sep = if p.contains('\\') { '\\' } else { '/' };
    let parts: Vec<&str> = p.split(['\\', '/']).collect();
    let head = parts[0];
    let mut tail = parts[parts.len() - 1].to_string();
    for i in (1..parts.len() - 1).rev() {
        let next = format!("{}{sep}{tail}", parts[i]);
        if head.chars().count() + 2 + next.chars().count() > max {
            break;
        }
        tail = next;
    }
    format!("{head}{sep}…{sep}{tail}")
}

/// util.ts baseName.
pub fn base_name(p: &str) -> String {
    p.split(['\\', '/']).filter(|s| !s.is_empty()).last().unwrap_or(p).to_string()
}

/// Windows paths: case-insensitive, either slash, trailing slash ignored.
pub fn same_path(a: &str, b: &str) -> bool {
    core::settings::same_path(a, b)
}

/// util.ts repoLabel: "owner/repo", plus the host when it isn't GitHub.
pub fn repo_label(host: &str, owner: &str, repo: &str) -> String {
    if host != "github.com" { format!("{owner}/{repo} · {host}") } else { format!("{owner}/{repo}") }
}

/// util.ts projectTitle / projectTitleParts / projectSubtitle.
pub fn project_titles(p: &core::workspace::ProjectEntry) -> (String, String, String, String) {
    let name = p.meta.as_ref().and_then(|m| m.name.as_deref()).map(str::trim).filter(|n| !n.is_empty());
    let remote = p.meta.as_ref().and_then(|m| m.source.remote.as_ref());
    let (title, owner, short) = match (name, remote) {
        (Some(n), _) => (n.to_string(), String::new(), n.to_string()),
        (None, Some(r)) => (format!("{}/{}", r.owner, r.repo), r.owner.clone(), r.repo.clone()),
        (None, None) => (p.folder.clone(), String::new(), p.folder.clone()),
    };
    let subtitle = match (name, remote) {
        (Some(_), Some(r)) => repo_label(&r.host, &r.owner, &r.repo),
        (Some(_), None) => String::new(),
        (None, Some(r)) if r.host != "github.com" => r.host.clone(),
        _ => String::new(),
    };
    (title, owner, short, subtitle)
}

/// util.ts uncommitted(s): staged + modified + untracked + conflicted.
pub fn uncommitted(s: &core::git::GitStatus) -> u32 {
    s.staged + s.modified + s.untracked + s.conflicted
}

// ---------------------------------------------------------------- types

pub fn section(s: core::meta::Section) -> ui::Section {
    match s {
        core::meta::Section::Projects => ui::Section::Projects,
        core::meta::Section::Reference => ui::Section::Reference,
        core::meta::Section::Archive => ui::Section::Archive,
    }
}

pub fn section_back(s: ui::Section) -> core::meta::Section {
    match s {
        ui::Section::Projects => core::meta::Section::Projects,
        ui::Section::Reference => core::meta::Section::Reference,
        ui::Section::Archive => core::meta::Section::Archive,
    }
}

pub fn remote_info(r: &core::meta::RemoteInfo) -> ui::RemoteInfo {
    ui::RemoteInfo { host: r.host.clone().into(), owner: r.owner.clone().into(), repo: r.repo.clone().into(), url: r.url.clone().into() }
}

pub fn repo_ref(r: &core::naming::RepoRef) -> ui::RepoRef {
    ui::RepoRef { host: r.host.clone().into(), owner: r.owner.clone().into(), repo: r.repo.clone().into() }
}

pub fn project_meta(m: &core::meta::ProjectMeta) -> ui::ProjectMeta {
    use core::meta::SourceKind as K;
    ui::ProjectMeta {
        version: m.version as i32,
        id: m.id.clone().into(),
        name: opt(&m.name),
        section: section(m.section),
        has_archived_from: m.archived_from.is_some(),
        archived_from: section(m.archived_from.unwrap_or(core::meta::Section::Projects)),
        archived_at: date(&m.archived_at),
        categories: strings(&m.categories),
        source_kind: match m.source.kind {
            K::Clone => ui::SourceKind::Clone,
            K::New => ui::SourceKind::New,
            K::Import => ui::SourceKind::Import,
            K::Adopted => ui::SourceKind::Adopted,
        },
        has_remote: m.source.remote.is_some(),
        remote: m.source.remote.as_ref().map(remote_info).unwrap_or_default(),
        imported_from: opt(&m.source.imported_from),
        created_at: m.created_at.to_rfc3339().into(),
    }
}

pub fn project(p: &core::workspace::ProjectEntry) -> ui::ProjectEntry {
    let (title, owner, name, subtitle) = project_titles(p);
    ui::ProjectEntry {
        folder: p.folder.clone().into(),
        path: p.path.clone().into(),
        section: section(p.section),
        managed: p.managed,
        is_git: p.is_git,
        has_meta: p.meta.is_some(),
        meta: p.meta.as_ref().map(project_meta).unwrap_or_default(),
        modified: date(&p.modified),
        title: title.into(),
        title_owner: owner.into(),
        title_name: name.into(),
        subtitle: subtitle.into(),
    }
}

pub fn category(c: &core::workspace::Category) -> ui::Category {
    ui::Category { id: c.id.clone().into(), name: c.name.clone().into(), color: hex_color(&c.color), hex: c.color.clone().into() }
}

pub fn workspace_config(c: &core::workspace::WorkspaceConfig) -> ui::WorkspaceConfig {
    ui::WorkspaceConfig {
        version: c.version as i32,
        name: c.name.clone().into(),
        created_at: c.created_at.to_rfc3339().into(),
        categories: model(c.categories.iter().map(category).collect()),
    }
}

pub fn workspace_view(w: &core::WorkspaceView) -> ui::WorkspaceView {
    ui::WorkspaceView { root: w.root.clone().into(), config: workspace_config(&w.config) }
}

pub fn folder_inspection(f: &core::workspace::FolderInspection) -> ui::FolderInspection {
    ui::FolderInspection { exists: f.exists, is_workspace: f.is_workspace, entry_count: f.entry_count as i32, name: f.name.clone().into() }
}

pub fn workspace_summary(w: &core::workspace::WorkspaceSummary) -> ui::WorkspaceSummary {
    ui::WorkspaceSummary {
        path: w.path.clone().into(),
        name: w.name.clone().into(),
        exists: w.exists,
        is_workspace: w.is_workspace,
        entry_count: w.entry_count as i32,
        projects: w.projects as i32,
    }
}

pub fn settings(s: &core::settings::Settings) -> ui::Settings {
    ui::Settings { workspaces: strings(&s.workspaces), last_workspace: opt(&s.last_workspace), github_client_id: opt(&s.github_client_id) }
}

pub fn environment(e: &core::system::Environment) -> ui::Environment {
    ui::Environment {
        tools: model(
            e.tools
                .iter()
                .map(|t| ui::Tool { name: t.name.clone().into(), found: t.found, path: opt(&t.path), required: t.required, note: t.note.clone().into() })
                .collect(),
        ),
        ready: e.ready,
    }
}

pub fn update_info(u: &core::updates::UpdateInfo) -> ui::UpdateInfo {
    ui::UpdateInfo { version: u.version.clone().into(), notes: opt(&u.notes), date: opt(&u.date) }
}

pub fn update_status(s: &core::updates::UpdateStatus) -> ui::UpdateStatus {
    ui::UpdateStatus {
        current: s.current.clone().into(),
        current_notes: opt(&s.current_notes),
        current_date: opt(&s.current_date),
        installed: s.installed,
        has_available: s.available.is_some(),
        available: s.available.as_ref().map(update_info).unwrap_or_default(),
    }
}

pub fn commit(c: &core::git::CommitInfo) -> ui::CommitInfo {
    ui::CommitInfo { id: c.id.clone().into(), summary: c.summary.clone().into(), author: c.author.clone().into(), time: date(&c.time) }
}

pub fn git_status(s: &core::git::GitStatus) -> ui::GitStatus {
    ui::GitStatus {
        branch: opt(&s.branch),
        detached: s.detached,
        unborn: s.unborn,
        staged: s.staged as i32,
        modified: s.modified as i32,
        untracked: s.untracked as i32,
        conflicted: s.conflicted as i32,
        upstream: opt(&s.upstream),
        ahead: num(s.ahead),
        behind: num(s.behind),
        unpushed: s.unpushed as i32,
        unpushed_capped: s.unpushed_capped,
        remotes: model(s.remotes.iter().map(|r| ui::RemoteEntry { name: r.name.clone().into(), url: r.url.clone().into() }).collect()),
        has_last_commit: s.last_commit.is_some(),
        last_commit: s.last_commit.as_ref().map(commit).unwrap_or_default(),
        submodules: s.submodules as i32,
        worktrees: s.worktrees as i32,
        default_branch: opt(&s.default_branch),
        shallow: s.shallow,
        single_branch: s.single_branch,
    }
}

pub fn submodule(s: &core::git::SubmoduleInfo) -> ui::SubmoduleInfo {
    ui::SubmoduleInfo {
        name: s.name.clone().into(),
        path: s.path.clone().into(),
        abs_path: s.abs_path.clone().into(),
        url: opt(&s.url),
        has_remote: s.remote.is_some(),
        remote: s.remote.as_ref().map(repo_ref).unwrap_or_default(),
        initialized: s.initialized,
        recorded: opt(&s.recorded),
        checked_out: opt(&s.checked_out),
        moved: s.moved,
        has_status: s.status.is_some(),
        status: s.status.as_ref().map(git_status).unwrap_or_default(),
    }
}

pub fn branch_list(b: &core::branches::BranchList) -> ui::BranchList {
    ui::BranchList {
        local: model(
            b.local
                .iter()
                .map(|l| ui::LocalBranch {
                    name: l.name.clone().into(),
                    current: l.current,
                    upstream: opt(&l.upstream),
                    upstream_gone: l.upstream_gone,
                    ahead: num(l.ahead),
                    behind: num(l.behind),
                    has_last_commit: l.last_commit.is_some(),
                    last_commit: l.last_commit.as_ref().map(commit).unwrap_or_default(),
                    safe_to_delete: l.safe_to_delete,
                })
                .collect(),
        ),
        remote: model(
            b.remote
                .iter()
                .map(|r| ui::RemoteBranch {
                    name: r.name.clone().into(),
                    remote: r.remote.clone().into(),
                    branch: r.branch.clone().into(),
                    has_last_commit: r.last_commit.is_some(),
                    last_commit: r.last_commit.as_ref().map(commit).unwrap_or_default(),
                    local: opt(&r.local),
                })
                .collect(),
        ),
        default_branch: opt(&b.default_branch),
        detached: b.detached,
    }
}

pub fn account(a: &core::github::Account) -> ui::Account {
    ui::Account {
        login: a.login.clone().into(),
        name: opt(&a.name),
        avatar_url: opt(&a.avatar_url),
        avatar: Image::default(),
        orgs: strings(&a.orgs),
        scopes: opt(&a.scopes),
        token: ui::TokenInfo {
            kind: a.token.kind.into(),
            expires_at: date(&a.token.expires_at),
            renews: a.token.renews,
            renew_until: date(&a.token.renew_until),
            pat_expires: opt(&a.token.pat_expires),
        },
    }
}

pub fn gh_repo(r: &core::github::GhRepo) -> ui::GhRepo {
    ui::GhRepo {
        full_name: r.full_name.clone().into(),
        owner: r.owner.clone().into(),
        name: r.name.clone().into(),
        private: r.private,
        fork: r.fork,
        archived: r.archived,
        description: opt(&r.description),
        pushed_at: opt(&r.pushed_at),
        html_url: r.html_url.clone().into(),
        stars: r.stars.min(i32::MAX as u64) as i32,
        language: opt(&r.language),
    }
}

pub fn device_code(d: &core::github::DeviceCode) -> ui::DeviceCode {
    ui::DeviceCode {
        device_code: d.device_code.clone().into(),
        user_code: d.user_code.clone().into(),
        verification_uri: d.verification_uri.clone().into(),
        expires_in: d.expires_in as i32,
        interval: d.interval as i32,
    }
}

pub fn import_inspection(i: &core::importer::ImportInspection) -> ui::ImportInspection {
    ui::ImportInspection {
        path: i.path.clone().into(),
        folder: i.folder.clone().into(),
        is_git: i.is_git,
        has_remote: i.remote.is_some(),
        remote: i.remote.as_ref().map(repo_ref).unwrap_or_default(),
        suggested_name: i.suggested_name.clone().into(),
    }
}

pub fn import_report(r: &core::importer::ImportReport) -> ui::ImportReport {
    ui::ImportReport { files: r.files as f32, bytes: r.bytes as f32, skipped_dirs: strings(&r.skipped_dirs), skipped_links: strings(&r.skipped_links) }
}

pub fn job_progress(e: &core::JobEvent) -> ui::JobProgress {
    ui::JobProgress {
        job_id: e.job_id.clone().into(),
        stage: e.progress.stage.clone().into(),
        current: e.progress.current as f32,
        total: e.progress.total as f32,
        bytes: e.progress.bytes as f32,
        detail: opt(&e.progress.detail),
    }
}

/// util.ts fmtBytes: "512 B", "3.4 KB", "12 MB".
pub fn fmt_bytes(n: f64) -> String {
    if n < 1024.0 {
        return format!("{n} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut v = n / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v < 10.0 { format!("{v:.1} {}", units[i]) } else { format!("{v:.0} {}", units[i]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex() {
        assert_eq!(hex_color("#ff0000"), Color::from_rgb_u8(255, 0, 0));
        assert_eq!(hex_color("#0f0"), Color::from_rgb_u8(0, 255, 0));
        // Anything else is the accent blue, including text whose bytes add up to 6 or 3
        // without being 6 or 3 characters (a hand-edited workspace.json).
        let accent = Color::from_rgb_u8(0x25, 0x63, 0xeb);
        assert_eq!(hex_color("blue"), accent);
        assert_eq!(hex_color("a€bc"), accent);
        assert_eq!(hex_color("#é0"), accent);
    }

    #[test]
    fn short() {
        assert_eq!(short_path("C:\\a", 48), "C:\\a");
        let p = "C:\\Users\\Someone\\Very\\Long\\Folder\\Names\\Workspaces\\Main";
        assert_eq!(short_path(p, 30), "C:\\…\\Names\\Workspaces\\Main");
    }

    #[test]
    fn base() {
        assert_eq!(base_name("D:\\Workspaces\\Projects\\hangar\\"), "hangar");
    }
}
