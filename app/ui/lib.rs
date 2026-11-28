//! The Rust side of the .slint files (main.slint): AppWindow, GalleryWindow (debug), every
//! exported global (App, Theme, the areas' *Api globals) and every struct and enum the UI
//! uses, under their .slint names. The app imports this crate as `ui` (`ui::ProjectEntry`,
//! `ui::Section::Projects`).
//!
//! The generated code is its own crate so that an edit to the app's Rust doesn't recompile it;
//! conversions between hangar-core's types and these are plain functions in the app
//! (src/convert.rs), not trait impls, so they can live there.
#![allow(clippy::all, unused)]

slint::include_modules!();
