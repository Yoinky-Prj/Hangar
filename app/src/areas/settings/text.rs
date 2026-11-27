//! Text the settings tabs compute: util.ts fmtDate, TokenLine, and the inline markup of the
//! hints (`mono` and **bold**) split into words for RichHint.

use chrono::{Datelike, Local, Timelike};
use slint::{ModelRc, SharedString};

use crate::convert;
use crate::ui::{RichRun, RichWord, TokenInfo};

/// util.ts fmtDate: `new Date(iso).toLocaleString()`. WebView2 formats with ICU in the UI
/// language; this is en-US's ("11/27/2026, 3:04:05 PM"), in local time.
pub fn fmt_date(iso: &str) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(iso) else { return String::new() };
    let t = t.with_timezone(&Local);
    let (pm, h) = t.hour12();
    format!("{}/{}/{}, {}:{:02}:{:02} {}", t.month(), t.day(), t.year(), h, t.minute(), t.second(), if pm { "PM" } else { "AM" })
}

/// <TokenLine token />
pub fn token_line(t: &TokenInfo) -> String {
    if t.kind == "pat" {
        return if t.pat_expires.is_empty() {
            "Personal access token · no expiry date".into()
        } else {
            format!("Personal access token · expires {}", t.pat_expires)
        };
    }
    if t.expires_at.is_empty() {
        return "Signed in through GitHub · token doesn't expire".into();
    }
    let until = convert::until_time(&t.expires_at);
    if t.renews {
        let mut s = format!("Short-lived token, renewed automatically (current one ends {until})");
        if !t.renew_until.is_empty() {
            s += &format!(" · sign in again if Hangar isn't used before {}", fmt_date(&t.renew_until));
        }
        return s;
    }
    format!("Short-lived token, ends {until}; sign in again after that")
}

/// Split a hint with `mono` and **bold** spans into words (runs joined without a space).
pub fn rich(src: &str) -> ModelRc<RichWord> {
    // (runs, followed by a space): a word also ends after a hyphen between letters, where
    // CSS may break the line too ("re-|cloned"), with no space after it
    let mut words: Vec<(Vec<RichRun>, bool)> = Vec::new();
    let mut runs: Vec<RichRun> = Vec::new();
    let mut cur = String::new();
    let (mut mono, mut bold) = (false, false);
    let flush = |cur: &mut String, runs: &mut Vec<RichRun>, mono: bool, bold: bool| {
        if !cur.is_empty() {
            runs.push(RichRun { text: SharedString::from(cur.as_str()), mono, bold });
            cur.clear();
        }
    };
    let mut chars = src.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '`' => {
                flush(&mut cur, &mut runs, mono, bold);
                mono = !mono;
            }
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                flush(&mut cur, &mut runs, mono, bold);
                bold = !bold;
            }
            ' ' => {
                flush(&mut cur, &mut runs, mono, bold);
                if !runs.is_empty() {
                    words.push((std::mem::take(&mut runs), true));
                }
            }
            '-' if !mono && cur.chars().last().is_some_and(char::is_alphabetic) && chars.peek().is_some_and(|c| c.is_alphabetic()) => {
                cur.push('-');
                flush(&mut cur, &mut runs, mono, bold);
                words.push((std::mem::take(&mut runs), false));
            }
            c => cur.push(c),
        }
    }
    flush(&mut cur, &mut runs, mono, bold);
    if !runs.is_empty() {
        words.push((runs, false));
    }
    convert::model(
        words
            .into_iter()
            .map(|(r, space_after)| RichWord { has_mono: r.iter().any(|r| r.mono), space_after, runs: convert::model(r) })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    #[test]
    fn rich_splits_runs() {
        let w = rich("for example `http://localhost`). Tick **Enable Device Flow**, then");
        let texts: Vec<Vec<(String, bool, bool)>> =
            w.iter().map(|w| w.runs.iter().map(|r| (r.text.to_string(), r.mono, r.bold)).collect()).collect();
        assert_eq!(texts[2], vec![("http://localhost".into(), true, false), (").".into(), false, false)]);
        assert_eq!(texts[4], vec![("Enable".into(), false, true)]);
        assert_eq!(texts[6], vec![("Flow".into(), false, true), (",".into(), false, false)]);
        assert_eq!(texts.len(), 8);
        assert!(w.row_data(0).unwrap().space_after && !w.row_data(7).unwrap().space_after);
        let h = rich("a deleted and re-cloned repo");
        let texts: Vec<String> = h.iter().map(|w| w.runs.iter().map(|r| r.text.to_string()).collect()).collect();
        assert_eq!(texts, vec!["a", "deleted", "and", "re-", "cloned", "repo"]);
        assert!(!h.row_data(3).unwrap().space_after);
    }
}

#[cfg(test)]
mod env_dump {
    /// `cargo test --bin hangar env_dump -- --ignored --nocapture`: the environment check, for
    /// the React harness's mock (ui/areas/settings/measure).
    #[test]
    #[ignore]
    fn env_dump() {
        for t in hangar_core::system::detect().tools {
            println!("{:?}", t);
        }
    }
}
