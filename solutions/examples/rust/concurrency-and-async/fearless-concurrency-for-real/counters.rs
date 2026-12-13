// aux: four threads counting to four million five ways: cost per increment and final count
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Instant;

const THREADS: u64 = 4;
const PER_THREAD: u64 = 1_000_000;

fn run(label: &str, work: impl Fn() + Sync, read: impl Fn() -> u64) {
    let t = Instant::now();
    thread::scope(|s| {
        for _ in 0..THREADS {
            s.spawn(&work);
        }
    });
    let ns = t.elapsed().as_secs_f64() * 1e9 / (THREADS * PER_THREAD) as f64;
    println!("{label:<40} {ns:>6.1} ns/increment   total {}", read());
}

fn main() {
    let m = Mutex::new(0u64);
    run(
        "Mutex<u64>",
        || {
            for _ in 0..PER_THREAD {
                *m.lock().unwrap() += 1;
            }
        },
        || *m.lock().unwrap(),
    );

    let a = AtomicU64::new(0);
    run(
        "AtomicU64::fetch_add(SeqCst)",
        || {
            for _ in 0..PER_THREAD {
                a.fetch_add(1, Ordering::SeqCst);
            }
        },
        || a.load(Ordering::SeqCst),
    );

    let a = AtomicU64::new(0);
    run(
        "AtomicU64::fetch_add(Relaxed)",
        || {
            for _ in 0..PER_THREAD {
                a.fetch_add(1, Ordering::Relaxed);
            }
        },
        || a.load(Ordering::Relaxed),
    );

    let a = AtomicU64::new(0);
    run(
        "load then store (not one operation)",
        || {
            for _ in 0..PER_THREAD {
                let v = a.load(Ordering::SeqCst);
                a.store(v + 1, Ordering::SeqCst);
            }
        },
        || a.load(Ordering::SeqCst),
    );

    let a = AtomicU64::new(0);
    run(
        "count locally, one fetch_add per thread",
        || {
            let mut local = 0;
            for _ in 0..PER_THREAD {
                local = std::hint::black_box(local + 1);
            }
            a.fetch_add(local, Ordering::Relaxed);
        },
        || a.load(Ordering::Relaxed),
    );
}
