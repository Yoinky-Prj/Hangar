//! The phase-1 areas. Each one owns its module here, its .slint files under ui/areas/ and one
//! registration line in ui/main.slint; see README.md "Ownership".
//!
//! REGISTRATION: one line per area below. Each `install` wires that area's globals and the
//! App callbacks it implements, and nothing else.

pub mod add_project;
pub mod settings;
pub mod start;
pub mod workspace;

use std::rc::Rc;

use crate::shell::Ctx;

pub fn install(ctx: &Rc<Ctx>) {
    workspace::install(ctx); // area: workspace
    add_project::install(ctx); // area: add-project
    settings::install(ctx); // area: settings
    start::install(ctx); // area: start
}
