//! What Hangar reports while work runs: clone/import progress and the
//! updater's news. The caller hands [`crate::Hangar::new`] one sink; it is
//! called from whichever thread the work runs on (a blocking-pool thread, the
//! update checker's thread), never the UI thread, so a UI forwards each event
//! to its own event loop.

use crate::git::JobProgress;
use crate::updates::UpdateInfo;

/// Progress of one clone or import; `job_id` is the id its caller passed in.
#[derive(Clone, Debug)]
pub struct JobEvent {
    pub job_id: String,
    pub progress: JobProgress,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// A clone or import moved on (at most every 120 ms).
    JobProgress(JobEvent),
    /// A newer release was found (by the hourly checker or
    /// [`crate::Hangar::check_for_update`]). The checker tells each version once.
    UpdateAvailable(UpdateInfo),
    /// Bytes of the installer downloaded so far, and its size.
    UpdateProgress { done: u64, total: u64 },
    /// The download is done and the installer runs.
    UpdateInstalling,
}

/// Receives [`Event`]s. Any `Fn(Event) + Send + Sync` closure is one.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: Event);
}

impl<F: Fn(Event) + Send + Sync> EventSink for F {
    fn emit(&self, event: Event) {
        self(event)
    }
}

/// Drops every event (tests, tools without a UI).
pub struct NoEvents;

impl EventSink for NoEvents {
    fn emit(&self, _event: Event) {}
}
