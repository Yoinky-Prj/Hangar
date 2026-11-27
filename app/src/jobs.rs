//! Long-running work in progress (clone, import, fetch, pull, branch switch), so closing the
//! window can warn instead of cutting it off halfway. A port of src/jobs.ts; UI thread only.
//!
//! ```ignore
//! let job = ctx.jobs.start("Fetching hangar", None);      // or Some(Box::new(move || cancel))
//! ctx.bridge.run(..., move |res| { drop(job); ... });     // ends when dropped (or job.end())
//! ```
//! `App.jobs` mirrors the list for the UI (CloseGuard, the Update dialog).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

type Cancel = Box<dyn Fn()>;
type Listener = Rc<dyn Fn()>;

pub struct RunningJob {
    pub id: u64,
    pub label: String,
    /// Asks the job to stop; the backend then cleans up (e.g. removes a half-cloned folder).
    pub cancel: Option<Cancel>,
}

#[derive(Default)]
pub struct Jobs {
    list: RefCell<Vec<RunningJob>>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next: Cell<u64>,
}

/// Ends its job when dropped.
pub struct JobGuard {
    jobs: Weak<Jobs>,
    id: u64,
}

impl JobGuard {
    pub fn end(self) {}
    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if let Some(jobs) = self.jobs.upgrade() {
            let removed = {
                let mut list = jobs.list.borrow_mut();
                let before = list.len();
                list.retain(|j| j.id != self.id);
                before != list.len()
            };
            if removed {
                jobs.changed();
            }
        }
    }
}

impl Jobs {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    fn changed(&self) {
        let ls: Vec<Listener> = self.listeners.borrow().iter().map(|(_, f)| f.clone()).collect();
        for f in ls {
            f();
        }
    }

    /// Register a job; it ends when the guard is dropped (success or not).
    pub fn start(self: &Rc<Self>, label: impl Into<String>, cancel: Option<Cancel>) -> JobGuard {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.list.borrow_mut().push(RunningJob { id, label: label.into(), cancel });
        self.changed();
        JobGuard { jobs: Rc::downgrade(self), id }
    }

    /// (id, label, cancellable) of every running job, oldest first.
    pub fn running(&self) -> Vec<(u64, String, bool)> {
        self.list.borrow().iter().map(|j| (j.id, j.label.clone(), j.cancel.is_some())).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.list.borrow().is_empty()
    }

    /// Ask every cancellable job to stop.
    pub fn cancel_all(&self) {
        for j in self.list.borrow().iter() {
            if let Some(c) = &j.cancel {
                c();
            }
        }
    }

    pub fn on_change(&self, f: impl Fn() + 'static) -> u64 {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.listeners.borrow_mut().push((id, Rc::new(f)));
        id
    }

    pub fn off_change(&self, id: u64) {
        self.listeners.borrow_mut().retain(|(i, _)| *i != id);
    }

    /// Calls `done` once nothing is running, or after `timeout`.
    pub fn when_idle(self: &Rc<Self>, timeout: Duration, done: impl FnOnce() + 'static) {
        if self.is_empty() {
            done();
            return;
        }
        let done: Rc<RefCell<Option<Box<dyn FnOnce()>>>> = Rc::new(RefCell::new(Some(Box::new(done))));
        let fire = {
            let done = done.clone();
            move || {
                if let Some(f) = done.borrow_mut().take() {
                    f();
                }
            }
        };
        let fire = Rc::new(fire);
        let weak = Rc::downgrade(self);
        let id = Rc::new(Cell::new(0));
        let listener_id = {
            let fire = fire.clone();
            let id = id.clone();
            let weak = weak.clone();
            self.on_change(move || {
                if let Some(jobs) = weak.upgrade()
                    && jobs.is_empty()
                {
                    jobs.off_change(id.get());
                    fire();
                }
            })
        };
        id.set(listener_id);
        slint::Timer::single_shot(timeout, move || {
            if let Some(jobs) = weak.upgrade() {
                jobs.off_change(listener_id);
            }
            fire();
        });
    }
}
