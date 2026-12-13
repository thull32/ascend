use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::JoinHandle;

/// A key-value store. Only ever used generically, never as `dyn Store`.
pub trait Store: Send + Sync {
    fn get(&self, key: &str) -> impl Future<Output = Option<String>> + Send;
    fn put(&self, key: &str, value: String) -> impl Future<Output = ()> + Send;
}

#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<String, String>>,
}

impl Store for MemoryStore {
    async fn get(&self, key: &str) -> Option<String> {
        self.map.lock().unwrap().get(key).cloned()
    }

    async fn put(&self, key: &str, value: String) {
        self.map.lock().unwrap().insert(key.to_string(), value);
    }
}

/// Wraps another store and adds network latency to every call.
pub struct Remote<S> {
    pub inner: S,
    pub latency: Duration,
}

impl<S: Store> Store for Remote<S> {
    async fn get(&self, key: &str) -> Option<String> {
        tokio::time::sleep(self.latency).await;
        self.inner.get(key).await
    }

    async fn put(&self, key: &str, value: String) {
        tokio::time::sleep(self.latency).await;
        self.inner.put(key, value).await;
    }
}

/// Copies `from` to `to` in a background task; the task returns whether `from` existed.
pub fn copy_in_background<S: Store + 'static>(
    store: Arc<S>,
    from: String,
    to: String,
) -> JoinHandle<bool> {
    tokio::spawn(async move {
        match store.get(&from).await {
            Some(value) => {
                store.put(&to, value).await;
                true
            }
            None => false,
        }
    })
}
