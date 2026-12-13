use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, interval_at};

/// Keeps `latest` fresh by calling `fetch` every `every`, until stopped.
pub struct Refresher {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Refresher {
    pub fn start<F, Fut>(every: Duration, latest: Arc<Mutex<Option<u64>>>, mut fetch: F) -> Self
    where
        F: FnMut() -> Fut + Send + 'static,
        Fut: Future<Output = u64> + Send + 'static,
    {
        let (stop, mut stopped) = watch::channel(false);
        let task = tokio::spawn(async move {
            let mut ticks = interval_at(Instant::now() + every, every);
            loop {
                // Stopping is only noticed while waiting; a refresh that has
                // started runs to the end below, outside the select!.
                tokio::select! {
                    biased; // a stop that is already pending wins over a missed tick
                    _ = stopped.changed() => return,
                    _ = ticks.tick() => {}
                }
                let value = fetch().await;
                *latest.lock().unwrap() = Some(value);
            }
        });
        Refresher { stop, task }
    }

    /// Stops refreshing and returns once the background task has exited. A
    /// refresh that has already started finishes, and its value is stored.
    pub async fn stop(self) {
        // The receiver may already be gone if the task has exited; that is fine.
        let _ = self.stop.send(true);
        self.task.await.expect("the refresher should not panic");
    }
}
