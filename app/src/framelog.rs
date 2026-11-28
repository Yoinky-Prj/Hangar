//! Frame timing, for measuring how the UI keeps up (debug builds, or a release build with
//! `--features framelog`; nothing in the shipped exe). `HANGAR_FRAMELOG=<file>`: src/frame.rs
//! records every pointer move Windows delivers (`m`) and every WM_PAINT, where winit renders the
//! frame (`p`, with how long it took), in microseconds since the first event; the file is
//! written every 256 events and when the window closes.
//!   m <t>          a WM_MOUSEMOVE arrived
//!   p <t> <dur>    a frame was rendered and presented (the pending move dispatched first)

use std::cell::RefCell;
use std::io::Write;
use std::time::Instant;

struct Log {
    file: std::path::PathBuf,
    start: Instant,
    lines: Vec<(u8, u64, u64)>,
}

thread_local! {
    static LOG: RefCell<Option<Log>> = RefCell::new(
        std::env::var_os("HANGAR_FRAMELOG").map(|f| Log { file: f.into(), start: Instant::now(), lines: Vec::new() })
    );
}

pub fn on() -> bool {
    LOG.with(|l| l.borrow().is_some())
}

pub fn now() -> Instant {
    Instant::now()
}

fn push(kind: u8, at: Instant, dur: u64) {
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        let Some(log) = l.as_mut() else { return };
        let t = at.saturating_duration_since(log.start).as_micros() as u64;
        log.lines.push((kind, t, dur));
        if log.lines.len() >= 256 {
            write(log);
        }
    });
}

pub fn mouse_move() {
    push(b'm', Instant::now(), 0);
}

pub fn painted(started: Instant) {
    push(b'p', started, started.elapsed().as_micros() as u64);
}

fn write(log: &mut Log) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log.file) {
        let mut s = String::new();
        for (k, t, d) in log.lines.drain(..) {
            s.push_str(&format!("{} {} {}\n", k as char, t, d));
        }
        let _ = f.write_all(s.as_bytes());
    }
}

pub fn flush() {
    LOG.with(|l| {
        if let Some(log) = l.borrow_mut().as_mut() {
            write(log);
        }
    });
}
