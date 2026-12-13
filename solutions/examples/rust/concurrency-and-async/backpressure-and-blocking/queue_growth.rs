// aux: a producer outrunning its consumer through an unbounded and a bounded mpsc channel
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

const EVENTS: usize = 100_000;
const PAYLOAD: usize = 1024;

struct Event {
    created: Instant,
    _payload: Vec<u8>,
}

fn rss_mib() -> f64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: f64 = statm.split_whitespace().nth(1).unwrap().parse().unwrap();
    pages * 4096.0 / (1024.0 * 1024.0)
}

/// The consumer needs 10 µs of CPU per event; the producer makes them as fast as it can.
fn consume(e: &Event) -> Duration {
    let start = Instant::now();
    while start.elapsed() < Duration::from_micros(10) {
        std::hint::spin_loop();
    }
    e.created.elapsed()
}

fn report(label: &str, mut lat: Vec<Duration>, peak_rss: f64, max_queued: usize, start: Instant) {
    lat.sort();
    let p = |q: f64| lat[((lat.len() as f64 - 1.0) * q) as usize];
    println!(
        "{label:<15} queued {max_queued:>6}  p50 {:>9.2?}  p99 {:>9.2?}  peak RSS {:>5.1} MiB  total {:.2?}",
        p(0.5),
        p(0.99),
        peak_rss,
        start.elapsed()
    );
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    // One mode per process, so the allocator's retained memory does not carry over.
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "unbounded" {
        unbounded().await
    } else {
        bounded().await
    }
}

async fn unbounded() {
    let start = Instant::now();
    let (tx, mut rx) = mpsc::unbounded_channel::<Event>();
    tokio::spawn(async move {
        for _ in 0..EVENTS {
            let _ = tx.send(Event { created: Instant::now(), _payload: vec![1; PAYLOAD] });
            tokio::task::yield_now().await;
        }
    });
    let mut lat = Vec::with_capacity(EVENTS);
    let (mut peak, mut max_queued) = (0.0f64, 0);
    while let Some(e) = rx.recv().await {
        lat.push(consume(&e));
        if lat.len() % 1000 == 0 {
            peak = peak.max(rss_mib());
            max_queued = max_queued.max(rx.len());
        }
    }
    report("unbounded", lat, peak, max_queued, start);
}

async fn bounded() {
    let start = Instant::now();
    let (tx, mut rx) = mpsc::channel::<Event>(1024);
    tokio::spawn(async move {
        for _ in 0..EVENTS {
            let _ = tx.send(Event { created: Instant::now(), _payload: vec![1; PAYLOAD] }).await;
            tokio::task::yield_now().await;
        }
    });
    let mut lat = Vec::with_capacity(EVENTS);
    let (mut peak, mut max_queued) = (0.0f64, 0);
    while let Some(e) = rx.recv().await {
        lat.push(consume(&e));
        if lat.len() % 1000 == 0 {
            peak = peak.max(rss_mib());
            max_queued = max_queued.max(rx.len());
        }
    }
    report("bounded (1024)", lat, peak, max_queued, start);
}
