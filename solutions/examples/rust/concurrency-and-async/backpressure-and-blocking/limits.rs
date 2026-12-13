use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::Instant;

/// Counts calls in flight and remembers the most seen at once.
#[derive(Default)]
struct Probe {
    now: AtomicUsize,
    max: AtomicUsize,
}

async fn fetch(probe: Arc<Probe>, id: u32) -> u32 {
    let n = probe.now.fetch_add(1, Ordering::SeqCst) + 1;
    probe.max.fetch_max(n, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(10 * (1 + u64::from(id % 3)))).await;
    probe.now.fetch_sub(1, Ordering::SeqCst);
    id * 100
}

/// At most `limit` fetches in flight; results in input order.
async fn fetch_all(ids: Vec<u32>, limit: usize, probe: Arc<Probe>) -> Vec<u32> {
    let n = ids.len();
    let permits = Arc::new(Semaphore::new(limit));
    let mut tasks = JoinSet::new();
    for (index, id) in ids.into_iter().enumerate() {
        // Wait for a permit *before* spawning: the loop itself is throttled,
        // so at most `limit` tasks are running at any moment.
        let permit = Arc::clone(&permits)
            .acquire_owned()
            .await
            .expect("the semaphore is never closed");
        let probe = Arc::clone(&probe);
        tasks.spawn(async move {
            let result = fetch(probe, id).await;
            drop(permit); // released when the task ends, even if it panics
            (index, result)
        });
    }
    let mut results = vec![0; n];
    while let Some(joined) = tasks.join_next().await {
        let (index, value) = joined.expect("fetch does not panic");
        results[index] = value;
    }
    results
}

#[tokio::main(flavor = "current_thread", start_paused = true)]
async fn main() {
    let probe = Arc::new(Probe::default());
    let start = Instant::now();
    let results = fetch_all((0..12).collect(), 4, Arc::clone(&probe)).await;
    println!("results: {results:?}");
    println!(
        "most in flight: {}, took {:?}",
        probe.max.load(Ordering::SeqCst),
        start.elapsed()
    );
}
