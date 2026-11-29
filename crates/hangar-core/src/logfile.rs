//! Hangar's log file, `<config>\hangar.log`: what went wrong where nobody was
//! looking. A release build has no console, and a panic there ends the process
//! at once (`panic = "abort"`), so without this file a crash leaves nothing.
//!
//! [`init`] names the file and installs the panic hook; call it first thing.
//! [`note`] adds a line (failures that have no window to show them in). After a
//! panic, [`take_crash`] returns what was written about it, once, so the next
//! start can say so.
//!
//! Not caught: a crash outside Rust (inside libgit2, say) and a stack overflow,
//! neither of which runs the panic hook.

use crate::paths::Paths;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const FILE: &str = "hangar.log";
/// The log before the last time it was started over.
const OLD_FILE: &str = "hangar.log.old";
/// The last panic's entry, until a start has reported it.
const CRASH_FILE: &str = "crash-report.txt";
/// The log starts over once it is this big (the old one is kept, one deep).
const MAX_BYTES: u64 = 256 * 1024;

/// The log of one config folder.
struct Log {
    dir: PathBuf,
    /// One writer at a time, so entries from two threads don't interleave.
    lock: Mutex<()>,
}

impl Log {
    fn new(dir: &Path) -> Self {
        Log { dir: dir.to_path_buf(), lock: Mutex::new(()) }
    }

    fn file(&self) -> PathBuf {
        self.dir.join(FILE)
    }

    /// Start the log over if it has grown past the limit.
    fn trim(&self) {
        let file = self.file();
        if fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES) {
            let _ = fs::rename(&file, self.dir.join(OLD_FILE));
        }
    }

    /// Add an entry: its first line gets the time, the rest are indented under it.
    fn write(&self, text: &str) {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::create_dir_all(&self.dir);
        let Ok(mut f) = OpenOptions::new().create(true).append(true).open(self.file()) else { return };
        let _ = f.write_all(entry(text).as_bytes());
    }

    fn record_crash(&self, text: &str) {
        self.write(text);
        let _ = fs::write(self.dir.join(CRASH_FILE), text);
    }

    fn take_crash(&self) -> Option<String> {
        let file = self.dir.join(CRASH_FILE);
        let text = fs::read_to_string(&file).ok()?;
        let _ = fs::remove_file(&file);
        Some(text).filter(|t| !t.trim().is_empty())
    }
}

fn entry(text: &str) -> String {
    let when = chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z");
    let mut out = String::new();
    for (i, line) in text.trim_end().lines().enumerate() {
        if i == 0 {
            out.push_str(&format!("{when}  {line}\n"));
        } else {
            out.push_str(&format!("    {line}\n"));
        }
    }
    out
}

static LOG: OnceLock<Log> = OnceLock::new();

/// Name the log file (in `paths`' config folder) and write every panic to it from now on.
/// `version` is the app's, noted with each panic. Call once, before anything that can fail.
pub fn init(paths: &Paths, version: &str) {
    let Some(dir) = paths.config_dir() else { return };
    if LOG.set(Log::new(dir)).is_err() {
        return;
    }
    if let Some(log) = LOG.get() {
        log.trim();
    }
    let version = version.to_string();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(log) = LOG.get() {
            log.record_crash(&describe_panic(info, &version));
        }
        // What Rust does itself: the message on stderr, where a debug run shows it.
        before(info);
    }));
}

fn describe_panic(info: &std::panic::PanicHookInfo<'_>, version: &str) -> String {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".into());
    let at = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "an unknown place".into());
    let thread = std::thread::current();
    let mut text = format!("PANIC in Hangar {version}, thread '{}', at {at}\n{message}", thread.name().unwrap_or("unnamed"));
    // A release build is stripped: its backtrace would be addresses without names.
    if cfg!(debug_assertions) {
        text.push_str(&format!("\n{}", std::backtrace::Backtrace::force_capture()));
    }
    text
}

/// Add a line to the log (and, in a debug build, print it). For a failure that has no
/// window to show it in; what the user is told some other way needn't be here.
pub fn note(text: impl std::fmt::Display) {
    let text = text.to_string();
    if cfg!(debug_assertions) {
        eprintln!("{text}");
    }
    if let Some(log) = LOG.get() {
        log.write(&text);
    }
}

/// What [`tell`] has kept for the user and no window has shown yet.
static TOLD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Like [`note`], and kept for the UI to show the user once ([`take_told`]): something that
/// happened behind their back and changes what they will see, where the code that found it
/// has no window to say so in.
pub fn tell(text: impl std::fmt::Display) {
    let text = text.to_string();
    note(&text);
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if !told.contains(&text) {
        told.push(text);
    }
}

/// Everything [`tell`] has kept since the last call, oldest first.
pub fn take_told() -> Vec<String> {
    std::mem::take(&mut *TOLD.lock().unwrap_or_else(|e| e.into_inner()))
}

/// What the log says about the panic that ended the previous run, if one did and no start
/// has reported it yet. Returns it once.
pub fn take_crash() -> Option<String> {
    LOG.get()?.take_crash()
}

/// The log file, once [`init`] has named it.
pub fn path() -> Option<PathBuf> {
    LOG.get().map(Log::file)
}

/// Open the log in the program Windows opens `.log` files with. `Ok(false)`: there is no log
/// yet, because nothing was ever written to it.
pub fn open() -> crate::AppResult<bool> {
    let Some(file) = path() else {
        return Err(crate::error::msg("There is no log: Hangar has no folder for its own files here."));
    };
    if !file.is_file() {
        return Ok(false);
    }
    open::that_detached(&file).map_err(|e| crate::error::msg(format!("Couldn't open {}: {e}", file.display())))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_has_the_time_on_its_first_line_and_the_rest_indented() {
        let t = tempfile::tempdir().unwrap();
        let log = Log::new(&t.path().join("config"));
        log.write("Couldn't update the jump list: access denied");
        log.write("PANIC in Hangar 1.2.3\nalready borrowed\n");
        let text = fs::read_to_string(log.file()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].ends_with("  Couldn't update the jump list: access denied"), "{text}");
        assert!(lines[0].starts_with("20"), "{text}");
        assert!(lines[1].ends_with("  PANIC in Hangar 1.2.3"), "{text}");
        assert_eq!(lines[2], "    already borrowed");
    }

    #[test]
    fn a_crash_is_reported_once() {
        let t = tempfile::tempdir().unwrap();
        let log = Log::new(t.path());
        assert_eq!(log.take_crash(), None);
        log.record_crash("PANIC in Hangar 1.2.3, thread 'main', at src/x.rs:1:1\nboom");
        assert!(fs::read_to_string(log.file()).unwrap().contains("boom"));
        assert_eq!(log.take_crash().as_deref(), Some("PANIC in Hangar 1.2.3, thread 'main', at src/x.rs:1:1\nboom"));
        assert_eq!(log.take_crash(), None);
        // The log keeps it.
        assert!(fs::read_to_string(log.file()).unwrap().contains("boom"));
    }

    #[test]
    fn a_big_log_starts_over_and_keeps_the_old_one() {
        let t = tempfile::tempdir().unwrap();
        let log = Log::new(t.path());
        fs::write(log.file(), vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        log.trim();
        assert!(!log.file().exists());
        assert_eq!(fs::metadata(t.path().join(OLD_FILE)).unwrap().len(), MAX_BYTES + 1);
        log.write("after");
        assert!(fs::read_to_string(log.file()).unwrap().ends_with("  after\n"));
        // A small log is left alone.
        log.trim();
        assert!(log.file().exists());
    }
}
