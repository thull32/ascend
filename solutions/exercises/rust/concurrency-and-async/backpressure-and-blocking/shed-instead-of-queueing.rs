use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;

/// The most metrics allowed to wait for the backend at once.
pub const CAPACITY: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    pub name: String,
    pub value: f64,
}

/// `record` refused the metric: the queue was full (or the shipper has stopped).
#[derive(Debug, PartialEq, Eq)]
pub struct Dropped;

/// Stands in for the metrics backend: shipping one metric takes 10 ms.
#[derive(Clone, Default)]
pub struct Backend {
    received: Arc<Mutex<Vec<Metric>>>,
}

impl Backend {
    pub async fn ship(&self, metric: Metric) {
        tokio::time::sleep(Duration::from_millis(10)).await;
        self.received.lock().unwrap().push(metric);
    }

    /// Everything the backend has received, in arrival order.
    pub fn received(&self) -> Vec<Metric> {
        self.received.lock().unwrap().clone()
    }
}

pub struct MetricsSink {
    queue: mpsc::Sender<Metric>,
    dropped: Arc<AtomicU64>,
}

impl MetricsSink {
    /// Starts the task that ships queued metrics to `backend`, one at a time.
    pub fn start(backend: Backend) -> Self {
        let (queue, mut pending) = mpsc::channel(CAPACITY);
        tokio::spawn(async move {
            while let Some(metric) = pending.recv().await {
                backend.ship(metric).await;
            }
        });
        MetricsSink {
            queue,
            dropped: Arc::default(),
        }
    }

    /// Called on request paths, so it must never wait: when the queue is
    /// full, the metric is shed and counted instead.
    pub fn record(&self, metric: Metric) -> Result<(), Dropped> {
        self.queue.try_send(metric).map_err(|_| {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            Dropped
        })
    }

    /// How many metrics `record` has refused.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}
