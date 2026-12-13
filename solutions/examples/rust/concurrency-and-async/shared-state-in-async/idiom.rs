use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Stands in for the database: every write takes 5 ms.
#[derive(Clone)]
pub struct Db;

impl Db {
    /// `UPDATE sessions SET hits = GREATEST(hits, $2) WHERE token = $1`:
    /// a write that arrives late cannot move the count backwards.
    pub async fn save_hits_at_least(&self, _token: &str, _hits: u64) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The lock lives inside a type whose methods are not `async`,
/// so no caller can hold the guard across an `.await`.
#[derive(Default)]
struct HitCounts(Mutex<HashMap<String, u64>>);

impl HitCounts {
    fn increment(&self, token: &str) -> u64 {
        let mut hits = self.0.lock().expect("no code panics while holding the lock");
        let n = hits.entry(token.to_string()).or_insert(0);
        *n += 1;
        *n
    } // guard dropped here, before anyone awaits
}

#[derive(Clone)]
pub struct Sessions {
    hits: Arc<HitCounts>,
    db: Db,
}

impl Sessions {
    pub async fn touch(&self, token: &str) -> u64 {
        let n = self.hits.increment(token);
        self.db.save_hits_at_least(token, n).await;
        n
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
