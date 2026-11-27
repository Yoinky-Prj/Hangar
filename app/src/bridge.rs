//! The bridge between the UI thread and hangar-core.
//!
//! hangar-core's calls come in three kinds (see crates/hangar-core/README.md): **async**
//! (network) ones run on the tokio runtime, **blocking** ones (git, scanning, moving folders)
//! on tokio's blocking pool, and **quick** ones (a small JSON read/write) may run right on the
//! UI thread. Never block the UI thread with the first two.
//!
//! Results come back on the UI thread, in the closure you pass, through
//! `slint::invoke_from_event_loop`. That closure isn't `Send`, so it can hold `Rc`s, the
//! window's handle and anything else that lives on the UI thread:
//!
//! ```ignore
//! let app = ctx.app.clone();
//! ctx.bridge.blocking(move |h| h.scan_projects(&root), move |res| {
//!     let Some(app) = app.upgrade() else { return };
//!     match res { Ok(list) => ..., Err(e) => toast_error(&app, e.to_string()) }
//! });
//! ctx.bridge.run(move |h| async move { h.git_fetch(&path).await }, move |res| { ... });
//! ```
//!
//! Backend events (clone/import progress, update news) arrive on worker threads and are
//! re-dispatched on the UI thread to whoever subscribed with [`Bridge::on_event`].

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hangar_core::{Event, Hangar};

type Done = Box<dyn FnOnce(Box<dyn Any + Send>)>;
type Listener = Rc<dyn Fn(&Event)>;

thread_local! {
    /// Completion callbacks waiting for their worker, by id (UI thread only).
    static PENDING: RefCell<HashMap<u64, Done>> = RefCell::new(HashMap::new());
    /// Backend event listeners (UI thread only).
    static LISTENERS: RefCell<Vec<(u64, Listener)>> = const { RefCell::new(Vec::new()) };
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Park `done` on the UI thread; returns the id a worker hands back with the result.
fn park<T: Send + 'static>(done: impl FnOnce(T) + 'static) -> u64 {
    let id = next_id();
    PENDING.with(|p| {
        p.borrow_mut().insert(
            id,
            Box::new(move |value: Box<dyn Any + Send>| {
                if let Ok(v) = value.downcast::<T>() {
                    done(*v);
                }
            }),
        )
    });
    id
}

/// From any thread: run the parked callback `id` with `value` on the UI thread.
fn deliver(id: u64, value: Box<dyn Any + Send>) {
    let _ = slint::invoke_from_event_loop(move || {
        let done = PENDING.with(|p| p.borrow_mut().remove(&id));
        if let Some(done) = done {
            done(value);
        }
    });
}

/// Handle to the backend and the threads that run it. Cheap to clone.
#[derive(Clone)]
pub struct Bridge {
    pub hangar: Arc<Hangar>,
    rt: tokio::runtime::Handle,
}

impl Bridge {
    pub fn new(hangar: Arc<Hangar>, rt: tokio::runtime::Handle) -> Self {
        Self { hangar, rt }
    }

    /// The tokio runtime (for `watch_for_updates` and the like).
    pub fn runtime(&self) -> &tokio::runtime::Handle {
        &self.rt
    }

    /// Run a **blocking** call on the worker pool; `done` gets its result on the UI thread.
    pub fn blocking<T: Send + 'static>(&self, work: impl FnOnce(&Hangar) -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
        let id = park(done);
        let h = self.hangar.clone();
        self.rt.spawn_blocking(move || {
            let v = work(&h);
            deliver(id, Box::new(v));
        });
    }

    /// Run an **async** call on the tokio runtime; `done` gets its result on the UI thread.
    pub fn run<T, F>(&self, work: impl FnOnce(Arc<Hangar>) -> F + Send + 'static, done: impl FnOnce(T) + 'static)
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let id = park(done);
        let h = self.hangar.clone();
        self.rt.spawn(async move {
            let v = work(h).await;
            deliver(id, Box::new(v));
        });
    }

    /// Run any blocking closure (not a backend call: a folder picker, a file read) on the
    /// worker pool; `done` gets its result on the UI thread.
    pub fn background<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
        let id = park(done);
        self.rt.spawn_blocking(move || {
            let v = work();
            deliver(id, Box::new(v));
        });
    }

    /// Listen to backend events on the UI thread. Keep the returned id to stop listening.
    pub fn on_event(&self, f: impl Fn(&Event) + 'static) -> u64 {
        let id = next_id();
        LISTENERS.with(|l| l.borrow_mut().push((id, Rc::new(f))));
        id
    }

    pub fn off_event(&self, id: u64) {
        LISTENERS.with(|l| l.borrow_mut().retain(|(i, _)| *i != id));
    }
}

/// The `EventSink` to hand to `Hangar::new`: forwards every event to the UI thread's
/// listeners.
pub fn event_sink() -> Arc<dyn hangar_core::EventSink> {
    Arc::new(|e: Event| {
        let _ = slint::invoke_from_event_loop(move || {
            let listeners: Vec<Listener> = LISTENERS.with(|l| l.borrow().iter().map(|(_, f)| f.clone()).collect());
            for f in listeners {
                f(&e);
            }
        });
    })
}

/// A fresh job id for `clone_repo` / `import_project` (the React UI uses randomUUID).
pub fn new_job_id() -> String {
    format!("job-{}-{}", std::process::id(), next_id())
}
