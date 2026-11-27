//! The Rust side of the .slint files (ui/main.slint): AppWindow, GalleryWindow (debug), every
//! exported global (App, Theme, the areas' *Api globals) and every struct and enum the UI
//! uses, under their .slint names (`ui::ProjectEntry`, `ui::Section::Projects`).
#![allow(clippy::all, unused)]

slint::include_modules!();
