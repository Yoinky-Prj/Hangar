//! What Hangar reports while work runs: clone/import progress and the
//! updater's news. The caller hands [`crate::Hangar::new`] one sink; it is
//! called from whichever thread the work runs on (a blocking-pool thread, the
//! update checker's thread), never the UI thread, so a UI forwards each event
//! to its own event loop.
//!
//! The Tauri app emitted every event to all windows under [`Event::name`], with
//! [`Event`]'s payload serialized as the React UI expected; both are left from then
//! (dropping them is a planned clean-up). The Slint app handles the events itself.

use crate::git::JobProgress;
use crate::updates::UpdateInfo;
use serde::Serialize;

/// Progress of one clone or import; `job_id` is the id its caller passed in.
/// Serializes as `{ jobId, stage, current, total, bytes, detail }`.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct JobEvent {
    pub job_id: String,
    #[serde(flatten)]
    pub progress: JobProgress,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// `job-progress`: a clone or import moved on (at most every 120 ms).
    JobProgress(JobEvent),
    /// `update-available`: a newer release was found (by the hourly checker or
    /// [`crate::Hangar::check_for_update`]). The checker tells each version once.
    UpdateAvailable(UpdateInfo),
    /// `update-progress`: bytes of the installer downloaded so far, and its
    /// size. Tauri payload: `[done, total]`.
    UpdateProgress { done: u64, total: u64 },
    /// `update-installing`: the download is done and the installer runs.
    /// Tauri payload: `null`.
    UpdateInstalling,
}

impl Event {
    pub const JOB_PROGRESS: &'static str = "job-progress";
    pub const UPDATE_AVAILABLE: &'static str = "update-available";
    pub const UPDATE_PROGRESS: &'static str = "update-progress";
    pub const UPDATE_INSTALLING: &'static str = "update-installing";

    /// The Tauri event name.
    pub fn name(&self) -> &'static str {
        match self {
            Event::JobProgress(_) => Self::JOB_PROGRESS,
            Event::UpdateAvailable(_) => Self::UPDATE_AVAILABLE,
            Event::UpdateProgress { .. } => Self::UPDATE_PROGRESS,
            Event::UpdateInstalling => Self::UPDATE_INSTALLING,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_event_serializes_flat() {
        let e = JobEvent {
            job_id: "j1".into(),
            progress: JobProgress { stage: "receiving".into(), current: 3, total: 9, bytes: 1024, detail: None },
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"jobId":"j1","stage":"receiving","current":3,"total":9,"bytes":1024,"detail":null}"#
        );
    }
}
