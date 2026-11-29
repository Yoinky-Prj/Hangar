//! hangar.exe: runs the app (src/lib.rs).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> Result<(), slint::PlatformError> {
    hangar::run(hangar::Extensions::default())
}
