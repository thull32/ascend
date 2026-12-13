// aux: allocator throughput under contention (glibc malloc vs musl's, same program)
use std::hint::black_box;
use std::thread;
use std::time::Instant;

const ROUNDS: usize = 2_000_000;

fn churn(seed: usize) -> usize {
    // A request-handler shape: short-lived buffers of mixed sizes, a few kept.
    let mut kept: Vec<Vec<u8>> = Vec::with_capacity(64);
    let mut total = 0;
    for i in 0..ROUNDS {
        let size = 16 + (i * 7 + seed) % 496;
        let buf = vec![0u8; size];
        total += black_box(&buf).len();
        if i % 32 == 0 {
            if kept.len() == 64 {
                kept.swap_remove(i % 64);
            }
            kept.push(buf);
        }
    }
    total
}

fn main() {
    let threads: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(4);
    let start = Instant::now();
    let handles: Vec<_> = (0..threads).map(|t| thread::spawn(move || churn(t))).collect();
    let total: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
    let elapsed = start.elapsed();
    let ops = (threads * ROUNDS) as f64;
    println!(
        "{threads} threads, {:.0} ns per allocation (thread time), {:.2} s, checksum {total}",
        elapsed.as_nanos() as f64 * threads as f64 / ops,
        elapsed.as_secs_f64()
    );
}
