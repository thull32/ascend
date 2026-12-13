use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Stands in for the database: every write takes 5 ms.
#[derive(Clone)]
pub struct Db;

impl Db {
    pub async fn save_hits(&self, _token: &str, _hits: u64) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[derive(Clone)]
pub struct Sessions {
    hits: Arc<tokio::sync::Mutex<HashMap<String, u64>>>,
    db: Db,
}

impl Sessions {
    pub async fn touch(&self, token: &str) -> u64 {
        let mut hits = self.hits.lock().await;
        let n = hits.entry(token.to_string()).or_insert(0);
        *n += 1;
        self.db.save_hits(token, *n).await;
        *n
    }
}

#[tokio::main]
async fn main() {
    let sessions = Sessions {
        hits: Arc::default(),
        db: Db,
    };
    let start = Instant::now();
    let mut requests = tokio::task::JoinSet::new();
    for user in 0..50 {
        let sessions = sessions.clone();
        requests.spawn(async move { sessions.touch(&format!("token-{user}")).await });
    }
    requests.join_all().await;
    println!("50 requests, 50 different sessions: {:?}", start.elapsed());
}
