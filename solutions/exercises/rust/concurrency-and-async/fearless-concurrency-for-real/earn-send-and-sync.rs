use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Allows each client at most `limit` requests per window. Every request
/// handler holds a clone; all clones share one set of counts.
#[derive(Clone)]
pub struct RateLimiter {
    limit: u32,
    counts: Arc<Mutex<HashMap<String, u32>>>,
    rejected: Arc<AtomicU64>,
}

impl RateLimiter {
    pub fn new(limit: u32) -> Self {
        RateLimiter {
            limit,
            counts: Arc::new(Mutex::new(HashMap::new())),
            rejected: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Counts a request from `client` and says whether it is allowed.
    pub fn check(&self, client: &str) -> bool {
        let mut counts = self
            .counts
            .lock()
            .expect("no code panics while holding the counts lock");
        let used = counts.entry(client.to_string()).or_insert(0);
        if *used >= self.limit {
            // A statistic read on its own: no other memory depends on it.
            self.rejected.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        *used += 1;
        true
    }

    /// Starts a new window: every client's count goes back to zero.
    pub fn reset(&self) {
        self.counts
            .lock()
            .expect("no code panics while holding the counts lock")
            .clear();
    }

    /// Requests rejected since the limiter was created, across all windows.
    pub fn rejected(&self) -> u64 {
        self.rejected.load(Ordering::Relaxed)
    }
}
