use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Stands in for the database. Every write takes 10 ms.
#[derive(Clone, Default)]
pub struct Db {
    saved: Arc<Mutex<HashMap<String, u64>>>,
}

impl Db {
    /// `UPDATE page_views SET views = GREATEST(views, $2) WHERE page = $1`:
    /// a write that arrives late cannot move the count backwards.
    pub async fn save_views_at_least(&self, page: &str, views: u64) {
        tokio::time::sleep(Duration::from_millis(10)).await;
        let mut saved = self.saved.lock().unwrap();
        let stored = saved.entry(page.to_string()).or_insert(0);
        *stored = (*stored).max(views);
    }

    /// What the database holds for `page`.
    pub fn saved(&self, page: &str) -> Option<u64> {
        self.saved.lock().unwrap().get(page).copied()
    }
}

#[derive(Clone)]
pub struct PageViews {
    counts: Arc<Mutex<HashMap<String, u64>>>,
    db: Db,
}

impl PageViews {
    pub fn new(db: Db) -> Self {
        PageViews {
            counts: Arc::default(),
            db,
        }
    }

    /// Counts one view of `page`, saves the new count and returns it.
    pub async fn record(&self, page: &str) -> u64 {
        let views = self.increment(page);
        self.db.save_views_at_least(page, views).await;
        views
    }

    /// The critical section: not `async`, so its guard cannot reach an `.await`.
    fn increment(&self, page: &str) -> u64 {
        let mut counts = self.counts.lock().unwrap();
        let views = counts.entry(page.to_string()).or_insert(0);
        *views += 1;
        *views
    }

    /// The count held in memory for `page`.
    pub fn count(&self, page: &str) -> u64 {
        self.counts.lock().unwrap().get(page).copied().unwrap_or(0)
    }
}
