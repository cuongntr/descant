//! The one task that owns the store (D-003). Everything else asks it through a channel, so
//! the store is used from one thread, in order, and never blocks the async server.

use std::thread::JoinHandle;

use descant_store::Store;
use tokio::sync::{mpsc, oneshot};

type Job = Box<dyn FnOnce(&mut Store) + Send>;

/// A handle to the writer. Cloning it is cheap; the writer stops when every handle is dropped.
#[derive(Debug, Clone)]
pub(crate) struct Writer {
    jobs: mpsc::UnboundedSender<Job>,
}

impl Writer {
    /// Moves the store into its own thread.
    pub(crate) fn start(mut store: Store) -> (Self, JoinHandle<()>) {
        let (jobs, mut queue) = mpsc::unbounded_channel::<Job>();
        let thread = std::thread::spawn(move || {
            while let Some(job) = queue.blocking_recv() {
                job(&mut store);
            }
        });
        (Self { jobs }, thread)
    }

    /// Runs `job` on the store and returns its result, or `None` if the writer has stopped.
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Store) -> T + Send + 'static,
    ) -> Option<T> {
        let (answer, answered) = oneshot::channel();
        let job: Job = Box::new(move |store| {
            let _ = answer.send(job(store));
        });
        self.jobs.send(job).ok()?;
        answered.await.ok()
    }
}
