use std::collections::HashMap;
use std::fmt::Debug;

/// Where a limiter keeps its counts. Users implement it for their own stores.
pub trait Store {
    fn get(&self, key: &str) -> Option<u32>;
    fn set(&mut self, key: &str, count: u32);
    /// New in 1.4: forget a key's count. The default sets it to zero, so
    /// stores written for 1.3 keep compiling; override it to delete the key.
    fn reset(&mut self, key: &str) {
        self.set(key, 0);
    }
}

#[derive(Debug, Default)]
pub struct MemoryStore {
    counts: HashMap<String, u32>,
}

impl Store for MemoryStore {
    fn get(&self, key: &str) -> Option<u32> {
        self.counts.get(key).copied()
    }

    fn set(&mut self, key: &str, count: u32) {
        self.counts.insert(key.to_string(), count);
    }

    fn reset(&mut self, key: &str) {
        self.counts.remove(key);
    }
}

/// `Send`, so a limiter can still move into a task or a thread, as in 1.3.
type DenyHook = Box<dyn Fn(&str) + Send>;

/// Allows each key `burst` hits, then denies it.
pub struct Limiter<S> {
    store: S,
    burst: u32,
    on_deny: Option<DenyHook>,
}

impl<S: Store> Limiter<S> {
    pub fn new(store: S, burst: u32) -> Self {
        Limiter {
            store,
            burst,
            on_deny: None,
        }
    }

    /// Counts a hit for `key`; returns whether it is allowed.
    pub fn hit(&mut self, key: &str) -> bool {
        let count = self.store.get(key).unwrap_or(0) + 1;
        self.store.set(key, count);
        let allowed = count <= self.burst;
        if !allowed && let Some(callback) = &self.on_deny {
            callback(key);
        }
        allowed
    }

    /// New in 1.4: calls `callback` with the key each time a hit is denied.
    #[must_use]
    pub fn on_deny(mut self, callback: impl Fn(&str) + Send + 'static) -> Self {
        self.on_deny = Some(Box::new(callback));
        self
    }

    /// New in 1.4: lets a blocked key through again.
    pub fn unblock(&mut self, key: &str) {
        self.store.reset(key);
    }
}

// The extra bound sits on the one method that needs it, not on every method.
impl<S: Store + Debug> Limiter<S> {
    /// New in 1.4: the store's state, for an operator's debug endpoint.
    pub fn debug_dump(&self) -> String {
        format!("{:?}", self.store)
    }
}
