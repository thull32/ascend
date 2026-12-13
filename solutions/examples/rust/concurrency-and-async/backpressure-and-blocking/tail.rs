// aux: request latency on a 4-worker runtime while 0, 1 or 4 tasks hog a worker with CPU work
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn spin(d: Duration) {
    let start = Instant::now();
    while start.elapsed() < d {
        std::hint::spin_loop();
    }
}

fn main() {
    let hogs: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let stop = Arc::new(AtomicBool::new(false));
        for _ in 0..hogs {
            let stop = stop.clone();
            // A "report" endpoint that does 50 ms of CPU between awaits.
            tokio::spawn(async move {
                while !stop.load(Ordering::Relaxed) {
                    spin(Duration::from_millis(50));
                    tokio::task::yield_now().await;
                }
            });
        }
        // 5,000 requests, one every 200 µs; each awaits 1 ms of "I/O".
        let mut requests = tokio::task::JoinSet::new();
        let mut pace = tokio::time::interval(Duration::from_micros(200));
        for _ in 0..5_000 {
            pace.tick().await;
            let arrived = Instant::now();
            requests.spawn(async move {
                tokio::time::sleep(Duration::from_millis(1)).await;
                arrived.elapsed()
            });
        }
        let mut lat = requests.join_all().await;
        stop.store(true, Ordering::Relaxed);
        lat.sort();
        let p = |q: f64| lat[((lat.len() - 1) as f64 * q) as usize];
        println!(
            "{hogs} hogging task(s): p50 {:>8.2?}  p99 {:>8.2?}  p99.9 {:>8.2?}  max {:>8.2?}",
            p(0.5),
            p(0.99),
            p(0.999),
            lat[lat.len() - 1]
        );
    });
}
