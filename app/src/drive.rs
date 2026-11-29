//! Debug builds only, for side-by-side checks: `HANGAR_DRIVE=<folder>` lets a script drive a
//! window through Slint's own event dispatch (`Window::dispatch_event`), so it works without
//! desktop input (which src/frame.rs would hit-test at the real cursor, and which other
//! windows on the desktop can intercept). Every 50 ms the window looks for `<dir>/cmd.txt`,
//! runs its lines, deletes it and writes `<dir>/done.txt`; `<dir>` is the folder for the
//! first window ("main") and `<folder>/<label>` for later ones. Lines (logical coordinates):
//!   move X Y | click X Y | dclick X Y | rclick X Y | press X Y | release X Y | wheel X Y DY
//!   type TEXT | key esc|enter|tab|backspace|down|up|left|right|space|f5|ctrl+f|ctrl+n|ctrl+a
//!   theme light|dark | motion on|off | add TAB (App.open-add-project) | settings TAB
//!   size W H | close | snap PATH (the window's pixels as a 32-bit BMP)
//!   panic [TEXT] (panics on the UI thread: the log file gets it, the next start says so)
//!   snapat MS PATH (a snap MS milliseconds later, while the event loop runs: mid-animation;
//!     PATH.ms gets the milliseconds that really passed)
//!   at MS LINE (LINE runs MS milliseconds later, while the event loop runs: a key repeat)
//!   dump (state, reported in done.txt) | layers (the layers' instances, likewise)
//!   heap [trim] (the process heaps' allocated / committed bytes, likewise; `trim` first asks
//!     Windows to decommit their free memory: HeapOptimizeResources)
//! Presses, keys and wheel first go through what src/shell/overlay.rs does before Slint sees
//! real input (closing layers go, tooltips hide, outside presses close menus and popovers).
//! Started by src/windows.rs for every window. Nothing here is in release builds, unless built
//! with `--features drive` (measuring).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, SharedString};

use crate::shell::Ctx;
use crate::shell::overlay::{self, Input};
use crate::ui;

thread_local! {
    /// One polling timer per window.
    static TIMERS: std::cell::RefCell<Vec<slint::Timer>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn install(ctx: &Rc<Ctx>) {
    let Ok(dir) = std::env::var("HANGAR_DRIVE") else { return };
    let mut dir = PathBuf::from(dir);
    if ctx.label != "main" {
        dir.push(&ctx.label);
    }
    let _ = std::fs::create_dir_all(&dir);
    let weak = ctx.app.clone();
    let t = slint::Timer::default();
    {
        t.start(slint::TimerMode::Repeated, Duration::from_millis(50), move || {
            let Some(app) = weak.upgrade() else { return };
            let cmd = dir.join("cmd.txt");
            let Ok(text) = std::fs::read_to_string(&cmd) else { return };
            let _ = std::fs::remove_file(&cmd);
            let mut log = String::new();
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                if let Err(e) = run(&app, line) {
                    log.push_str(&format!("{line}: {e}\n"));
                }
            }
            let _ = std::fs::write(dir.join("done.txt"), if log.is_empty() { "ok\n".to_string() } else { log });
        });
    }
    TIMERS.with(|ts| ts.borrow_mut().push(t));
}

/// The window's pixels (Window::take_snapshot) as a top-down 32-bit BMP.
fn snap(app: &ui::AppWindow, path: &str) -> Result<(), String> {
    let buf = app.window().take_snapshot().map_err(|e| e.to_string())?;
    let (w, h) = (buf.width(), buf.height());
    let size = 54 + w * h * 4;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes()); // top-down
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for px in buf.as_slice() {
        out.extend_from_slice(&[px.b, px.g, px.r, 255]);
    }
    std::fs::write(path, out).map_err(|e| e.to_string())
}

/// The process heaps (Rust's allocations and libgit2's malloc both land in the process heap):
/// allocated / committed MiB from HeapSummary. With `trim`, HeapOptimizeResources first
/// decommits their free memory (measuring what is free but still committed).
#[cfg(windows)]
fn heaps(trim: bool) -> String {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Memory::{GetProcessHeaps, HEAP_SUMMARY, HeapOptimizeResources, HeapSetInformation, HeapSummary};
    /// HEAP_OPTIMIZE_RESOURCES_INFORMATION
    #[repr(C)]
    struct Optimize {
        version: u32,
        flags: u32,
    }
    let mib = |b: usize| b as f64 / 1048576.0;
    let mut out = String::new();
    // SAFETY: plain Win32 calls with buffers that outlive them.
    unsafe {
        if trim {
            let o = Optimize { version: 1, flags: 0 };
            let ok = HeapSetInformation(std::ptr::null_mut(), HeapOptimizeResources, (&o as *const Optimize).cast(), size_of::<Optimize>());
            out.push_str(if ok != 0 { "trimmed; " } else { "trim failed; " });
        }
        let mut hs: [HANDLE; 64] = [std::ptr::null_mut(); 64];
        let n = (GetProcessHeaps(64, hs.as_mut_ptr()) as usize).min(64);
        let (mut alloc, mut commit, mut each) = (0, 0, Vec::new());
        for &h in &hs[..n] {
            let mut s = HEAP_SUMMARY { cb: size_of::<HEAP_SUMMARY>() as u32, cbAllocated: 0, cbCommitted: 0, cbReserved: 0, cbMaxReserve: 0 };
            if HeapSummary(h, 0, &mut s) != 0 {
                alloc += s.cbAllocated;
                commit += s.cbCommitted;
                each.push(format!("{:.1}/{:.1}", mib(s.cbAllocated), mib(s.cbCommitted)));
            }
        }
        out.push_str(&format!("heaps={n} allocated={:.1} committed={:.1} MiB [{}]", mib(alloc), mib(commit), each.join(" ")));
    }
    out
}

fn pos(args: &[&str]) -> Result<LogicalPosition, String> {
    let x: f32 = args.first().and_then(|s| s.parse().ok()).ok_or("x?")?;
    let y: f32 = args.get(1).and_then(|s| s.parse().ok()).ok_or("y?")?;
    Ok(LogicalPosition::new(x, y))
}

fn run(app: &ui::AppWindow, line: &str) -> Result<(), String> {
    let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
    let args: Vec<&str> = rest.split_whitespace().collect();
    let w = app.window();
    let ev = |e: WindowEvent| w.dispatch_event_with_result(e).map(|_| ()).map_err(|e| e.to_string());
    let left = PointerEventButton::Left;
    // what the window hook does before real input reaches Slint
    let pre = |i: Input| overlay::before(app, i, &|| app.invoke_focus_window(), &|| crate::shell::layers::cut_all(app));
    let press = |p: LogicalPosition| pre(Input::Press(p.x, p.y));
    match cmd {
        "move" => ev(WindowEvent::PointerMoved { position: pos(&args)? })?,
        "press" => {
            let p = pos(&args)?;
            press(p);
            ev(WindowEvent::PointerPressed { position: p, button: left })?;
        }
        "release" => ev(WindowEvent::PointerReleased { position: pos(&args)?, button: left })?,
        "rclick" => {
            let p = pos(&args)?;
            ev(WindowEvent::PointerMoved { position: p })?;
            press(p);
            ev(WindowEvent::PointerPressed { position: p, button: PointerEventButton::Right })?;
            ev(WindowEvent::PointerReleased { position: p, button: PointerEventButton::Right })?;
        }
        "click" | "dclick" => {
            let p = pos(&args)?;
            ev(WindowEvent::PointerMoved { position: p })?;
            for _ in 0..if cmd == "dclick" { 2 } else { 1 } {
                press(p);
                ev(WindowEvent::PointerPressed { position: p, button: left })?;
                ev(WindowEvent::PointerReleased { position: p, button: left })?;
            }
        }
        "wheel" => {
            let p = pos(&args)?;
            let dy: f32 = args.get(2).and_then(|s| s.parse().ok()).ok_or("dy?")?;
            pre(Input::Wheel);
            ev(WindowEvent::PointerScrolled { position: p, delta_x: 0.0, delta_y: dy })?;
        }
        "type" => {
            for c in rest.chars() {
                let t = SharedString::from(c.to_string());
                pre(Input::Key);
                ev(WindowEvent::KeyPressed { text: t.clone() })?;
                ev(WindowEvent::KeyReleased { text: t })?;
            }
        }
        "key" if rest.starts_with("ctrl+") => {
            let c: SharedString = Key::Control.into();
            let t = SharedString::from(&rest[5..]);
            pre(Input::Key);
            ev(WindowEvent::KeyPressed { text: c.clone() })?;
            ev(WindowEvent::KeyPressed { text: t.clone() })?;
            ev(WindowEvent::KeyReleased { text: t })?;
            ev(WindowEvent::KeyReleased { text: c })?;
        }
        "key" => {
            let k: SharedString = match rest {
                "left" => Key::LeftArrow.into(),
                "right" => Key::RightArrow.into(),
                "f5" => Key::F5.into(),
                "esc" => Key::Escape.into(),
                "enter" => Key::Return.into(),
                "tab" => Key::Tab.into(),
                "backspace" => Key::Backspace.into(),
                "down" => Key::DownArrow.into(),
                "up" => Key::UpArrow.into(),
                "space" => " ".into(),
                other => return Err(format!("unknown key {other}")),
            };
            pre(Input::Key);
            ev(WindowEvent::KeyPressed { text: k.clone() })?;
            ev(WindowEvent::KeyReleased { text: k })?;
        }
        // The layers' instances: id, c when closing, h when handing the backdrop over (as an
        // "error" line, for done.txt).
        "layers" => {
            let list = |m: slint::ModelRc<ui::Layer>| {
                slint::Model::iter(&m)
                    .map(|l| format!("{}{}{}", l.id, if l.closing { "c" } else { "" }, if l.handover { "h" } else { "" }))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            let toasts = app.global::<ui::App>().get_toasts();
            return Err(format!(
                "setup=[{}] add=[{}] settings=[{}] picker=[{}] update=[{}] guard=[{}] switcher=[{}] menu=[{}] toasts=[{}]",
                list(app.global::<ui::SetupApi>().get_layers()),
                list(app.global::<ui::AddProjectApi>().get_layers()),
                list(app.global::<ui::SettingsApi>().get_layers()),
                list(app.global::<ui::SettingsApi>().get_picker_layers()),
                list(app.global::<ui::UpdateApi>().get_layers()),
                list(app.global::<ui::CloseGuardApi>().get_layers()),
                list(app.global::<ui::SwitcherApi>().get_layers()),
                list(app.global::<ui::WorkspaceApi>().get_menu_layers()),
                slint::Model::iter(&toasts).map(|t| format!("{}{}", t.id, if t.leaving { "l" } else { "" })).collect::<Vec<_>>().join(","),
            ));
        }
        // Report state (as an "error" line, so it lands in done.txt).
        "dump" => {
            let a = app.global::<ui::AddProjectApi>();
            let st = app.global::<ui::SettingsApi>();
            return Err(format!(
                "open={} tab={} busy={} account={:?} route={:?} settings={}/{} jobs={} guard={}",
                a.get_open(),
                a.get_tab(),
                a.get_busy(),
                app.global::<ui::App>().get_account_state(),
                app.global::<ui::App>().get_route(),
                st.get_open(),
                st.get_tab(),
                slint::Model::row_count(&app.global::<ui::App>().get_jobs()),
                app.global::<ui::CloseGuardApi>().get_asking()
            ));
        }
        #[cfg(windows)]
        "heap" => return Err(heaps(rest == "trim")),
        "theme" => app.global::<ui::Theme>().set_dark(rest == "dark"),
        "motion" => app.global::<ui::Theme>().set_reduce_motion(rest == "off"),
        "add" => app.global::<ui::App>().invoke_open_add_project(rest.into()),
        "settings" => app.global::<ui::App>().invoke_open_settings(rest.into()),
        "snap" => snap(app, rest)?,
        "snapat" => {
            let (ms, path) = rest.split_once(' ').ok_or("snapat MS PATH")?;
            let ms: u64 = ms.parse().map_err(|_| "snapat MS PATH")?;
            let (weak, path, t0) = (app.as_weak(), path.to_string(), std::time::Instant::now());
            slint::Timer::single_shot(Duration::from_millis(ms), move || {
                if let Some(app) = weak.upgrade() {
                    // when it was really taken (the log next to the picture)
                    let at = t0.elapsed().as_millis();
                    let _ = snap(&app, &path);
                    let _ = std::fs::write(format!("{path}.ms"), at.to_string());
                }
            });
        }
        "at" => {
            let (ms, line) = rest.split_once(' ').ok_or("at MS LINE")?;
            let ms: u64 = ms.parse().map_err(|_| "at MS LINE")?;
            let (weak, line) = (app.as_weak(), line.to_string());
            slint::Timer::single_shot(Duration::from_millis(ms), move || {
                if let Some(app) = weak.upgrade() {
                    let _ = run(&app, &line);
                }
            });
        }
        // A panic on the UI thread, to see what hangar-core's logfile.rs keeps of one.
        "panic" => panic!("{}", if rest.is_empty() { "asked for by HANGAR_DRIVE" } else { rest }),
        // The title bar's x (goes through the close guard while jobs run).
        "close" => app.global::<ui::App>().invoke_close_window(),
        "size" => {
            let p = pos(&args)?;
            w.set_size(slint::LogicalSize::new(p.x, p.y));
        }
        other => return Err(format!("unknown command {other}")),
    }
    Ok(())
}
