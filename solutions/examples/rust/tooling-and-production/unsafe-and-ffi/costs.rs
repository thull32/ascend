// aux: what the safe replacements cost (UTF-8 validation of a short key, a relaxed atomic add)
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Instant;

static COUNTER: AtomicU64 = AtomicU64::new(0);
const N: u32 = 50_000_000;

fn per_op(label: &str, f: impl Fn()) {
    let start = Instant::now();
    for _ in 0..N {
        f();
    }
    let ns = start.elapsed().as_nanos() as f64 / f64::from(N);
    println!("{label:<44} {ns:>6.2} ns");
}

fn main() {
    let key: &[u8] = b"user:42";
    per_op("from_utf8 on a 7-byte key", || {
        black_box(std::str::from_utf8(black_box(key)).is_ok());
    });
    per_op("from_utf8_unchecked on the same key", || {
        // SAFETY: a byte-string literal of ASCII characters is valid UTF-8.
        black_box(unsafe { std::str::from_utf8_unchecked(black_box(key)) });
    });
    per_op("fetch_add(Relaxed), one thread", || {
        COUNTER.fetch_add(1, Ordering::Relaxed);
    });
    for threads in [4_u32, 16] {
        let start = Instant::now();
        let per_thread = N / threads;
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                thread::spawn(move || {
                    for _ in 0..per_thread {
                        COUNTER.fetch_add(1, Ordering::Relaxed);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let ns = start.elapsed().as_nanos() as f64 / f64::from(per_thread * threads);
        println!("{:<44} {ns:>6.2} ns", format!("fetch_add(Relaxed), {threads} threads, wall/op"));
    }
}
