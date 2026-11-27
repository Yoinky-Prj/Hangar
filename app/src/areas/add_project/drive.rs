//! Debug builds only, for side-by-side checks: `HANGAR_DRIVE=<folder>` lets a script drive the
//! window through Slint's own event dispatch (`Window::dispatch_event`), so it works without
//! desktop input (which the tools here can't inject, and which src/frame.rs would hit-test at
//! the real cursor). Every 50 ms the app looks for `<folder>/cmd.txt`, runs its lines, deletes
//! it and writes `<folder>/done.txt`. Lines (logical window coordinates):
//!   move X Y | click X Y | dclick X Y | press X Y | release X Y | wheel X Y DY
//!   type TEXT | key esc|enter|tab|backspace|down|up|space
//!   theme light|dark | motion on|off | add TAB (App.open-add-project) | size W H | close
//!   dump (state, reported in done.txt)
//! Nothing here is compiled into release builds; drop it (or move it to the foundation for
//! every area) at cut-over.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, SharedString};

use crate::shell::Ctx;
use crate::ui;

thread_local! {
    static TIMER: slint::Timer = slint::Timer::default();
}

pub fn install(ctx: &Rc<Ctx>) {
    let Ok(dir) = std::env::var("HANGAR_DRIVE") else { return };
    let dir = PathBuf::from(dir);
    let weak = ctx.app.clone();
    TIMER.with(|t| {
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
    });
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
    match cmd {
        "move" => ev(WindowEvent::PointerMoved { position: pos(&args)? })?,
        "press" => ev(WindowEvent::PointerPressed { position: pos(&args)?, button: left })?,
        "release" => ev(WindowEvent::PointerReleased { position: pos(&args)?, button: left })?,
        "click" | "dclick" => {
            let p = pos(&args)?;
            ev(WindowEvent::PointerMoved { position: p })?;
            for _ in 0..if cmd == "dclick" { 2 } else { 1 } {
                ev(WindowEvent::PointerPressed { position: p, button: left })?;
                ev(WindowEvent::PointerReleased { position: p, button: left })?;
            }
        }
        "wheel" => {
            let p = pos(&args)?;
            let dy: f32 = args.get(2).and_then(|s| s.parse().ok()).ok_or("dy?")?;
            ev(WindowEvent::PointerScrolled { position: p, delta_x: 0.0, delta_y: dy })?;
        }
        "type" => {
            for c in rest.chars() {
                let t = SharedString::from(c.to_string());
                ev(WindowEvent::KeyPressed { text: t.clone() })?;
                ev(WindowEvent::KeyReleased { text: t })?;
            }
        }
        "key" => {
            let k: SharedString = match rest {
                "esc" => Key::Escape.into(),
                "enter" => Key::Return.into(),
                "tab" => Key::Tab.into(),
                "backspace" => Key::Backspace.into(),
                "down" => Key::DownArrow.into(),
                "up" => Key::UpArrow.into(),
                "space" => " ".into(),
                other => return Err(format!("unknown key {other}")),
            };
            ev(WindowEvent::KeyPressed { text: k.clone() })?;
            ev(WindowEvent::KeyReleased { text: k })?;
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
        "theme" => app.global::<ui::Theme>().set_dark(rest == "dark"),
        "motion" => app.global::<ui::Theme>().set_reduce_motion(rest == "off"),
        "add" => app.global::<ui::App>().invoke_open_add_project(rest.into()),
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
