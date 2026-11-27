//! Windows and launch arguments.
//!
//! `hangar.exe --workspace <path>` opens that workspace, `--new-window` opens
//! a window on the start screen, and a plain start reopens the last workspace.
//! Hangar runs as a single process: a second launch hands its arguments to the
//! running app (which opens or focuses a window) and exits.
//!
//! This module is the toolkit-free part: parsing the arguments, and
//! [`Windows`], the record of what each window was opened for and shows. The
//! UI owns the windows themselves and calls these as they open, focus and close.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use serde::Serialize;

#[derive(Debug, PartialEq)]
pub enum Launch {
    /// Plain start: the last workspace opened, or the start screen.
    Default,
    NewWindow,
    Workspace(String),
}

/// Reads Hangar's own arguments (the program path must already be skipped).
pub fn parse(args: &[String]) -> Launch {
    let mut it = args.iter();
    let mut out = Launch::Default;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--workspace" => {
                if let Some(p) = it.next().filter(|p| !p.trim().is_empty()) {
                    out = Launch::Workspace(p.clone());
                }
            }
            "--new-window" if out == Launch::Default => out = Launch::NewWindow,
            _ => {}
        }
    }
    out
}

/// Quotes one argument for a Windows command line (backslashes only need
/// doubling right before a quote, e.g. a drive root like `D:\`).
pub fn quote_arg(s: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in s.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        let n = if c == '"' { slashes * 2 + 1 } else { slashes };
        out.extend(std::iter::repeat_n('\\', n));
        out.push(c);
        slashes = 0;
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// What a window opens when its UI starts. Neither field set: the last
/// workspace opened (a plain start).
#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Intent {
    pub workspace: Option<String>,
    pub start_screen: bool,
}

impl Intent {
    pub fn from_launch(l: Launch) -> Intent {
        match l {
            Launch::Default => Intent::default(),
            Launch::NewWindow => Intent { workspace: None, start_screen: true },
            Launch::Workspace(p) => Intent { workspace: Some(p), start_screen: false },
        }
    }
}

/// What each open window was opened for and shows, keyed by a label the UI
/// picks (Tauri's window label: "main" for the first window, then from
/// [`Windows::next_label`]).
#[derive(Default)]
pub struct Windows {
    next: AtomicU32,
    /// What a window should open when its UI starts.
    intents: Mutex<HashMap<String, Intent>>,
    /// The workspace each window shows.
    showing: Mutex<HashMap<String, String>>,
    /// The window focused most recently.
    last_focused: Mutex<Option<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Windows {
    /// A label for another window: "w1", "w2", ...
    pub fn next_label(&self) -> String {
        format!("w{}", self.next.fetch_add(1, Ordering::SeqCst) + 1)
    }

    pub fn set_intent(&self, label: &str, intent: Intent) {
        if intent != Intent::default() {
            lock(&self.intents).insert(label.to_string(), intent);
        }
    }

    /// What this window was opened for. Not consumed: the UI may start twice
    /// (dev mode, a reload) and should land in the same place.
    pub fn intent(&self, label: &str) -> Intent {
        lock(&self.intents).get(label).cloned().unwrap_or_default()
    }

    /// The UI reports which workspace a window shows (None: the start
    /// screen), so a jump-list click can focus that window.
    pub fn set_showing(&self, label: &str, path: Option<String>) {
        let mut showing = lock(&self.showing);
        match path {
            Some(p) => showing.insert(label.to_string(), p),
            None => showing.remove(label),
        };
    }

    pub fn focused(&self, label: &str) {
        *lock(&self.last_focused) = Some(label.to_string());
    }

    /// The window focused most recently, if it's still open.
    pub fn last_focused(&self) -> Option<String> {
        lock(&self.last_focused).clone()
    }

    /// The workspace a window shows (None: the start screen).
    pub fn showing_in(&self, label: &str) -> Option<String> {
        lock(&self.showing).get(label).cloned()
    }

    pub fn closed(&self, label: &str) {
        lock(&self.intents).remove(label);
        lock(&self.showing).remove(label);
        let mut last = lock(&self.last_focused);
        if last.as_deref() == Some(label) {
            *last = None;
        }
    }

    /// The window showing this workspace, if any.
    pub fn window_showing(&self, path: &str) -> Option<String> {
        lock(&self.showing).iter().find(|(_, p)| crate::settings::same_path(p, path)).map(|(l, _)| l.clone())
    }
}

/// A window's title: "<workspace> — Hangar", or "Hangar" on the start screen.
pub fn window_title(workspace_name: Option<&str>) -> String {
    match workspace_name {
        Some(n) if !n.trim().is_empty() => format!("{n} \u{2014} Hangar"),
        _ => "Hangar".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_arguments() {
        assert_eq!(parse(&args(&[])), Launch::Default);
        assert_eq!(parse(&args(&["--new-window"])), Launch::NewWindow);
        assert_eq!(parse(&args(&["--workspace", "D:\\Work Space"])), Launch::Workspace("D:\\Work Space".into()));
        assert_eq!(parse(&args(&["--workspace"])), Launch::Default);
    }

    #[test]
    fn tracks_windows() {
        let w = Windows::default();
        assert_eq!(w.next_label(), "w1");
        assert_eq!(w.next_label(), "w2");
        w.set_intent("main", Intent::default());
        assert_eq!(w.intent("main"), Intent::default());
        w.set_intent("w1", Intent::from_launch(Launch::NewWindow));
        assert!(w.intent("w1").start_screen);
        w.set_showing("main", Some(r"D:\Work".into()));
        assert_eq!(w.window_showing("d:/work/").as_deref(), Some("main"));
        w.focused("main");
        assert_eq!(w.last_focused().as_deref(), Some("main"));
        w.closed("main");
        assert_eq!(w.last_focused(), None);
        assert_eq!(w.showing_in("main"), None);
        w.set_showing("w1", Some(r"D:\Work".into()));
        w.set_showing("w1", None);
        assert_eq!(w.showing_in("w1"), None);
    }

    #[test]
    fn titles_name_the_workspace() {
        assert_eq!(window_title(Some("Work")), "Work \u{2014} Hangar");
        assert_eq!(window_title(Some("  ")), "Hangar");
        assert_eq!(window_title(None), "Hangar");
    }

    #[test]
    fn quotes_paths() {
        assert_eq!(quote_arg("D:\\Workspaces"), "\"D:\\Workspaces\"");
        assert_eq!(quote_arg("D:\\"), "\"D:\\\\\"");
        assert_eq!(quote_arg("C:\\My Work\\x"), "\"C:\\My Work\\x\"");
    }
}
