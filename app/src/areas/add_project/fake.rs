//! Debug builds only (and release builds made with `--features drive`, for measuring), for
//! side-by-side checks: `HANGAR_FAKE_GITHUB=1` makes the dialog act as if the GitHub account
//! `octo-dev` (orgs: `octo-labs`) were signed in and lists made-up repos instead of calling
//! GitHub, so the signed-in "From GitHub" tab can be compared without a real sign-in. The
//! React build gets the same data through DevTools (see the area's hand-over note). Nothing
//! here is compiled into the shipped exe.
//!
//! For measuring: `HANGAR_FAKE_GITHUB_REPOS=<n>` adds n generated repos to the list, and
//! `HANGAR_FAKE_AVATAR=<url>` gives the account an avatar (a local URL: nothing calls GitHub).

use std::time::Duration;

use hangar_core as core;
use core::github::{Account, GhRepo, TokenInfo};

use crate::shell::Ctx;

pub fn enabled() -> bool {
    std::env::var("HANGAR_FAKE_GITHUB").is_ok_and(|v| v == "1")
}

/// Show the fake account as signed in (before the dialog opens).
pub fn sign_in(ctx: &Ctx) {
    if enabled() && ctx.account().flatten().map(|a| a.login).as_deref() != Some("octo-dev") {
        ctx.set_account(Some(Some(account())), None);
    }
}

fn account() -> Account {
    Account {
        login: "octo-dev".into(),
        name: Some("Octo Dev".into()),
        avatar_url: std::env::var("HANGAR_FAKE_AVATAR").ok().filter(|u| !u.is_empty()),
        orgs: vec!["octo-labs".into()],
        scopes: Some("repo read:org".into()),
        token: TokenInfo { kind: "device", expires_at: None, renews: true, renew_until: None, pat_expires: None },
    }
}

fn repo(full: &str, private: bool, fork: bool, archived: bool, desc: Option<&str>, pushed: &str, stars: u64, lang: Option<&str>) -> GhRepo {
    let (owner, name) = full.split_once('/').unwrap_or(("", full));
    GhRepo {
        full_name: full.into(),
        owner: owner.into(),
        name: name.into(),
        private,
        fork,
        archived,
        description: desc.map(Into::into),
        pushed_at: Some(pushed.into()),
        html_url: format!("https://github.com/{full}"),
        stars,
        language: lang.map(Into::into),
    }
}

/// The same list as `fake-github.json` in the hand-over note (GitHub's order: last pushed),
/// then `HANGAR_FAKE_GITHUB_REPOS` generated ones.
pub fn repos() -> Vec<GhRepo> {
    let mut list = vec![
        repo("octo-dev/dotfiles", true, false, false, Some("My Windows and shell setup"), "2026-11-27T06:00:00Z", 0, Some("Shell")),
        repo("octo-labs/website", true, false, false, Some("The labs website"), "2026-11-26T09:00:00Z", 12, Some("TypeScript")),
        repo("octo-dev/hangar-notes", false, false, false, Some("Notes and sketches"), "2026-11-24T09:00:00Z", 3, None),
        repo("octo-labs/renderer", false, false, false, Some("A tiny software renderer in Rust"), "2026-11-22T09:00:00Z", 1284, Some("Rust")),
        repo("octo-dev/Hello-World", false, true, false, Some("My first repository on GitHub!"), "2026-10-28T09:00:00Z", 1, None),
        repo("octocat/Spoon-Knife", false, false, false, Some("This repo is for demonstration purposes only."), "2026-09-27T09:00:00Z", 13042, Some("HTML")),
        repo("octocat/Hello-World", false, false, false, Some("My first repository on GitHub!"), "2025-11-27T09:00:00Z", 3104, None),
        repo("octo-labs/old-tools", false, false, true, None, "2024-05-01T09:00:00Z", 4, Some("Python")),
    ];
    let extra = std::env::var("HANGAR_FAKE_GITHUB_REPOS").ok().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    let owners = ["octo-dev", "octo-labs", "octo-tools", "octo-archive"];
    for i in 0..extra {
        let full = format!("{}/generated-repo-{i:04}", owners[i % owners.len()]);
        let desc = format!("Generated repo {i} for measuring: a description about as long as a real one");
        let pushed = format!("2025-{:02}-{:02}T09:00:00Z", 12 - i % 12, 1 + i % 28);
        list.push(repo(&full, i % 3 == 0, i % 7 == 0, i % 11 == 0, Some(&desc), &pushed, (i * 37 % 500) as u64, Some("Rust")));
    }
    list
}

/// github_list_repos, with a short wait so the loading state shows.
pub fn list_repos() -> core::AppResult<Vec<GhRepo>> {
    std::thread::sleep(Duration::from_millis(700));
    Ok(repos())
}
