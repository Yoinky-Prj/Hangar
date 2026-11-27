//! StartUtil: util.ts helpers for the start area's .slint files (pure callbacks), and
//! MarkdownNotes' parser.

use slint::{ComponentHandle, ModelRc, SharedString};

use crate::convert;
use crate::ui::{AppWindow, NoteBlock, NoteSpan, NoteWord, StartUtil};

pub fn install(app: &AppWindow) {
    let g = app.global::<StartUtil>();
    g.on_short_path(|p, max| convert::short_path(&p, max.max(8) as usize).into());
    g.on_base_name(|p| convert::base_name(&p).into());
    g.on_same_path(|a, b| convert::same_path(&a, &b));
    g.on_short_date(|iso| short_date(&iso).into());
    g.on_fmt_bytes(|n| convert::fmt_bytes(n.max(0.0).round() as f64).into());
    g.on_parse_notes(|text| notes_model(&text));
    g.on_dash_path(|w, h, r| dash_path(w, h, r).into());
}

/// util.ts fmtShortDate: `toLocaleDateString(undefined, { year, month: "short", day })` in the
/// WebView's locale, en-US: "Nov 20, 2026", in local time. "" for none or an unreadable date.
pub fn short_date(iso: &str) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    use chrono::Datelike;
    let iso = iso.trim();
    if iso.is_empty() {
        return String::new();
    }
    let local = if let Ok(t) = chrono::DateTime::parse_from_rfc3339(iso) {
        t.with_timezone(&chrono::Local).date_naive()
    } else if let Ok(d) = chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d") {
        // `new Date("2026-11-20")` is UTC midnight: the local date can be the day before.
        let utc = d.and_hms_opt(0, 0, 0).map(|t| t.and_utc());
        match utc {
            Some(t) => t.with_timezone(&chrono::Local).date_naive(),
            None => return String::new(),
        }
    } else {
        return String::new();
    };
    format!("{} {}, {}", MONTHS[local.month0() as usize], local.day(), local.year())
}

// ---------------------------------------------------------------- MarkdownNotes

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    H4,
    P,
    Li,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub code: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    kind: Kind,
    /// Words (spans that stay together), one space apart.
    pub words: Vec<Vec<Span>>,
    /// First / last item of its <ul>.
    first_li: bool,
    last_li: bool,
    pub gap_before: f32,
    pub gap_after: f32,
}

/// renderInline: `code` and **bold** runs (the regex `(`[^`]+`|\*\*[^*]+\*\*)`).
fn inline(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, out: &mut Vec<Span>| {
        if !plain.is_empty() {
            out.push(Span { text: std::mem::take(plain), bold: false, code: false });
        }
    };
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`'
            && let Some(j) = (i + 1..chars.len()).find(|&j| chars[j] == '`')
            && j > i + 1
        {
            flush(&mut plain, &mut out);
            out.push(Span { text: chars[i + 1..j].iter().collect(), bold: false, code: true });
            i = j + 1;
            continue;
        }
        if chars[i] == '*' && chars.get(i + 1) == Some(&'*') {
            // [^*]+ then **
            if let Some(k) = (i + 2..chars.len()).find(|&k| chars[k] == '*')
                && k > i + 2
                && chars.get(k + 1) == Some(&'*')
            {
                flush(&mut plain, &mut out);
                out.push(Span { text: chars[i + 2..k].iter().collect(), bold: true, code: false });
                i = k + 2;
                continue;
            }
        }
        plain.push(chars[i]);
        i += 1;
    }
    flush(&mut plain, &mut out);
    out
}

/// Inline spans as words: white space separates words (and collapses, as in HTML); a code span
/// stays one word (its box isn't split); touching runs ("`foo`,") form one word.
fn words(spans: &[Span]) -> Vec<Vec<Span>> {
    let mut out: Vec<Vec<Span>> = Vec::new();
    let mut cur: Vec<Span> = Vec::new();
    let push = |cur: &mut Vec<Span>, s: Span| {
        if let Some(last) = cur.last_mut()
            && last.bold == s.bold
            && last.code == s.code
            && !s.code
        {
            last.text.push_str(&s.text);
        } else {
            cur.push(s);
        }
    };
    for s in spans {
        if s.code {
            let text = s.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            push(&mut cur, Span { text, bold: false, code: true });
            continue;
        }
        let mut piece = String::new();
        for c in s.text.chars() {
            if c.is_whitespace() {
                if !piece.is_empty() {
                    push(&mut cur, Span { text: std::mem::take(&mut piece), bold: s.bold, code: false });
                }
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            } else {
                piece.push(c);
            }
        }
        if !piece.is_empty() {
            push(&mut cur, Span { text: piece, bold: s.bold, code: false });
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// MarkdownNotes' parse: `#`..`####` headings (h4), `-` / `*` bullets (grouped into lists by
/// blank lines and other blocks), everything else a paragraph per line. Then the CSS margins of
/// `.md-notes` (h4 10 0 4, first-child 0; p 4 0; ul 4 0 6; li 0 0 3), collapsed between
/// siblings as the browser does, become each block's gap.
pub fn parse_notes(text: &str) -> Vec<Block> {
    let text = text.replace("\r\n", "\n");
    let mut blocks: Vec<Block> = Vec::new();
    let mut bullets: Vec<String> = Vec::new();
    let flush = |bullets: &mut Vec<String>, blocks: &mut Vec<Block>| {
        let n = bullets.len();
        for (i, b) in bullets.drain(..).enumerate() {
            blocks.push(Block { kind: Kind::Li, words: words(&inline(&b)), first_li: i == 0, last_li: i + 1 == n, gap_before: 0.0, gap_after: 0.0 });
        }
    };
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() {
            flush(&mut bullets, &mut blocks);
            continue;
        }
        // ^#{1,4}\s+(.*)$
        let hashes = line.chars().take_while(|&c| c == '#').count();
        if (1..=4).contains(&hashes) {
            let rest = &line[hashes..];
            if rest.starts_with(char::is_whitespace) {
                flush(&mut bullets, &mut blocks);
                blocks.push(Block { kind: Kind::H4, words: words(&inline(rest.trim_start())), first_li: false, last_li: false, gap_before: 0.0, gap_after: 0.0 });
                continue;
            }
        }
        // ^[-*]\s+(.*)$
        if (line.starts_with('-') || line.starts_with('*')) && line[1..].starts_with(char::is_whitespace) {
            bullets.push(line[1..].trim_start().to_string());
            continue;
        }
        flush(&mut bullets, &mut blocks);
        blocks.push(Block { kind: Kind::P, words: words(&inline(line)), first_li: false, last_li: false, gap_before: 0.0, gap_after: 0.0 });
    }
    flush(&mut bullets, &mut blocks);
    // Margins: (top, bottom) of each block as it meets its siblings.
    let n = blocks.len();
    let margins: Vec<(f32, f32)> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| match b.kind {
            Kind::H4 => (if i == 0 { 0.0 } else { 10.0 }, 4.0),
            Kind::P => (4.0, 4.0),
            // the <ul>'s margins collapse with its first / last item's
            Kind::Li => (if b.first_li { 4.0 } else { 0.0 }, if b.last_li { 6.0 } else { 3.0 }),
        })
        .collect();
    for i in 0..n {
        blocks[i].gap_before = if i == 0 { margins[0].0 } else { margins[i - 1].1.max(margins[i].0) };
        blocks[i].gap_after = margins[i].1;
    }
    blocks
}

fn notes_model(text: &str) -> ModelRc<NoteBlock> {
    let blocks = parse_notes(text);
    convert::model(
        blocks
            .into_iter()
            .map(|b| NoteBlock {
                kind: match b.kind {
                    Kind::H4 => "h4",
                    Kind::P => "p",
                    Kind::Li => "li",
                }
                .into(),
                words: convert::model(
                    b.words
                        .into_iter()
                        .map(|w| NoteWord {
                            spans: convert::model(w.into_iter().map(|s| NoteSpan { text: SharedString::from(s.text), bold: s.bold, code: s.code }).collect()),
                        })
                        .collect(),
                ),
                gap_before: b.gap_before,
                gap_after: b.gap_after,
            })
            .collect(),
    )
}

// ---------------------------------------------------------------- dashed outline

/// `border: 1px dashed` around a w x h box with corner radius r, as an SVG path of the dashes
/// (stroke it 1 px wide). The outline runs through the middle of the border; dashes are 3 px
/// with gaps near 3 px, stretched so each side holds a whole number of them, and the corners
/// carry on the pattern along their arcs (Chromium strokes a dashed rounded border as one
/// path).
pub fn dash_path(w: f32, h: f32, r: f32) -> String {
    use std::f32::consts::{FRAC_PI_2, PI};
    use std::fmt::Write;
    if w < 4.0 || h < 4.0 {
        return String::new();
    }
    let (x0, y0, x1, y1) = (0.5, 0.5, w - 0.5, h - 0.5);
    let r = (r - 0.5).clamp(0.0, ((x1 - x0) / 2.0).min((y1 - y0) / 2.0));
    // The outline as segments: (start point, kind) walked clockwise from the top-left arc's end.
    enum Seg {
        Line((f32, f32), (f32, f32)),
        Arc((f32, f32), f32), // centre, start angle (each arc turns 90° clockwise)
    }
    let segs = [
        Seg::Line((x0 + r, y0), (x1 - r, y0)),
        Seg::Arc((x1 - r, y0 + r), -FRAC_PI_2),
        Seg::Line((x1, y0 + r), (x1, y1 - r)),
        Seg::Arc((x1 - r, y1 - r), 0.0),
        Seg::Line((x1 - r, y1), (x0 + r, y1)),
        Seg::Arc((x0 + r, y1 - r), FRAC_PI_2),
        Seg::Line((x0, y1 - r), (x0, y0 + r)),
        Seg::Arc((x0 + r, y0 + r), PI),
    ];
    let seg_len = |s: &Seg| match s {
        Seg::Line(a, b) => ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt(),
        Seg::Arc(..) => r * FRAC_PI_2,
    };
    let point = |s: &Seg, t: f32| -> (f32, f32) {
        match s {
            Seg::Line(a, b) => {
                let l = seg_len(s).max(0.0001);
                (a.0 + (b.0 - a.0) * t / l, a.1 + (b.1 - a.1) * t / l)
            }
            Seg::Arc(c, a0) => {
                let a = a0 + if r > 0.0 { t / r } else { 0.0 };
                (c.0 + r * a.cos(), c.1 + r * a.sin())
            }
        }
    };
    let total: f32 = segs.iter().map(seg_len).sum();
    let dash = 3.0f32;
    let count = (total / (2.0 * dash)).round().max(1.0);
    let period = total / count;
    let mut out = String::new();
    // Each dash: from s to s + dash along the outline, starting half a dash into the top side.
    let mut s = 0.0f32;
    while s < total - 0.01 {
        let (a, b) = (s, (s + dash).min(total));
        let mut pos = 0.0f32;
        let mut started = false;
        for seg in &segs {
            let l = seg_len(seg);
            let (lo, hi) = (pos, pos + l);
            if b > lo && a < hi && l > 0.0 {
                let ta = (a.max(lo) - lo).max(0.0);
                let tb = (b.min(hi) - lo).min(l);
                let p = point(seg, ta);
                if !started {
                    let _ = write!(out, "M{:.2} {:.2}", p.0, p.1);
                    started = true;
                }
                // arcs in small steps, lines straight
                let steps = match seg {
                    Seg::Line(..) => 1,
                    Seg::Arc(..) => ((tb - ta) / 1.0).ceil().max(1.0) as usize,
                };
                for k in 1..=steps {
                    let q = point(seg, ta + (tb - ta) * k as f32 / steps as f32);
                    let _ = write!(out, " L{:.2} {:.2}", q.0, q.1);
                }
            }
            pos = hi;
        }
        s += period;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|b| {
                let w: Vec<String> = b.words.iter().map(|w| w.iter().map(|s| if s.code { format!("`{}`", s.text) } else if s.bold { format!("**{}**", s.text) } else { s.text.clone() }).collect::<String>()).collect();
                format!("{:?} {} {} {}", b.kind, b.gap_before, b.gap_after, w.join(" "))
            })
            .collect()
    }

    #[test]
    fn notes() {
        let b = parse_notes("## What's new\r\n- **Faster** start, see `hangar --gallery`.\n- Fix\n\nThanks!\n#nohash\n* star item");
        assert_eq!(
            plain(&b),
            vec![
                "H4 0 4 What's new",
                "Li 4 3 **Faster** start, see `hangar --gallery`.",
                "Li 3 6 Fix",
                "P 6 4 Thanks!",
                "P 4 4 #nohash",
                "Li 4 6 star item",
            ]
        );
        let b = parse_notes("Intro\n### Later heading\n**a b** c");
        assert_eq!(plain(&b), vec!["P 4 4 Intro", "H4 10 4 Later heading", "P 4 4 **a** **b** c"]);
        assert!(parse_notes("").is_empty());
        // unclosed markers stay plain
        let b = parse_notes("a `b and **c");
        assert_eq!(plain(&b), vec!["P 4 4 a `b and **c"]);
    }

    #[test]
    fn dates() {
        assert_eq!(short_date(""), "");
        assert_eq!(short_date("nonsense"), "");
        let d = short_date("2026-11-20T12:00:00Z");
        assert!(d.ends_with(", 2026") && d.starts_with("Nov "), "{d}");
    }

    #[test]
    fn dashes() {
        let p = dash_path(398.0, 56.0, 12.0);
        assert!(p.starts_with('M') && p.matches('M').count() > 100, "{}", &p[..80]);
    }
}
