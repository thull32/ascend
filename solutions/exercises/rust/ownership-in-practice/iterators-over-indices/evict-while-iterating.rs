use std::collections::HashMap;

pub struct Session {
    pub user: String,
    pub expires_at: u64,
}

#[derive(Default)]
pub struct Sessions {
    by_id: HashMap<String, Session>,
}

impl Sessions {
    pub fn insert(&mut self, id: String, user: String, expires_at: u64) {
        self.by_id.insert(id, Session { user, expires_at });
    }

    pub fn get(&self, id: &str) -> Option<&Session> {
        self.by_id.get(id)
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// Removes every session that has expired at `now` and returns the removed
    /// sessions' ids, sorted.
    pub fn evict_expired(&mut self, now: u64) -> Vec<String> {
        // `extract_if` removes matching entries and yields them by value, so the
        // ids come out owned: nothing borrowed from the map is left behind.
        let mut evicted: Vec<String> = self
            .by_id
            .extract_if(|_, session| session.expires_at <= now)
            .map(|(id, _)| id)
            .collect();
        evicted.sort();
        evicted
    }
}
