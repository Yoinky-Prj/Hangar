//! Hangar's backend, with no UI toolkit: workspaces and project metadata, git
//! (bundled libgit2), GitHub (device-flow sign-in, repo search and listing,
//! tokens in the OS credential store), app settings, the environment check,
//! updates, the Windows jump list and launch arguments.
//!
//! Start with [`Hangar`]: one value with a method for every command the UI
//! calls. The modules underneath are public too, for work the facade doesn't
//! cover. See README.md for the API by area and its threading rules.

pub mod branches;
pub mod error;
pub mod events;
pub mod git;
pub mod github;
mod hangar;
pub mod importer;
pub mod jumplist;
pub mod launch;
pub mod logfile;
pub mod meta;
pub mod naming;
pub mod paths;
pub mod settings;
pub mod system;
pub mod updates;
pub mod workspace;

pub use error::{AppError, AppResult};
pub use events::{Event, EventSink, JobEvent, NoEvents};
pub use hangar::{CloneArgs, Hangar, ImportArgs, ImportResult, NewProjectArgs, WorkspaceView};
pub use paths::Paths;
pub use updates::ExitForUpdate;
