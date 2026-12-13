// aux: measures Rc and Arc clone+drop against a plain borrow, Arc clones contended across threads, and a read-mostly map behind Mutex, RwLock or no lock
use std::collections::HashMap;
use std::hint::black_box;
use std::rc::Rc;
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Instant;

const N: u32 = 20_000_000;

fn best_ns(rounds: usize, ops: u32, mut f: impl FnMut()) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..rounds {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed().as_secs_f64() / ops as f64 * 1e9);
    }
    best
}

#[inline(never)]
fn read_len(v: &[u64]) -> usize {
    v.len()
}

fn main() {
    let v = vec![1u64; 16];
    let rc = Rc::new(v.clone());
    let arc = Arc::new(v.clone());
    let borrow = best_ns(5, N, || {
        for _ in 0..N {
            black_box(read_len(black_box(&v)));
        }
    });
    let rc_t = best_ns(5, N, || {
        for _ in 0..N {
            let c = Rc::clone(black_box(&rc));
            black_box(read_len(&c));
        }
    });
    let arc_t = best_ns(5, N, || {
        for _ in 0..N {
            let c = Arc::clone(black_box(&arc));
            black_box(read_len(&c));
        }
    });
    println!("one thread: borrow {borrow:.2} ns, Rc clone+drop {rc_t:.2} ns, Arc clone+drop {arc_t:.2} ns");

    let n = N / 10;
    for threads in [1, 2, 4, 8] {
        let shared = Arc::new(v.clone());
        let ns = best_ns(3, n, || {
            thread::scope(|s| {
                for _ in 0..threads {
                    s.spawn(|| {
                        for _ in 0..n {
                            let c = Arc::clone(black_box(&shared));
                            black_box(read_len(&c));
                        }
                    });
                }
            });
        });
        println!("{threads} threads cloning one Arc: {ns:.1} ns per clone+drop, per thread");
    }

    // A read-mostly lookup table, read by 8 threads.
    let table: HashMap<u64, u64> = (0..1024).map(|k| (k, k * 2)).collect();
    let lookups = 2_000_000u32;
    let plain = Arc::new(table.clone());
    let mutex = Arc::new(Mutex::new(table.clone()));
    let rwlock = Arc::new(RwLock::new(table));
    for threads in [1, 8] {
        let run = |get: &(dyn Fn(u64) -> u64 + Sync)| {
            best_ns(3, lookups, || {
                thread::scope(|s| {
                    for t in 0..threads {
                        s.spawn(move || {
                            let mut sum = 0u64;
                            for i in 0..lookups as u64 {
                                sum = sum.wrapping_add(get((i * 7 + t) & 1023));
                            }
                            black_box(sum);
                        });
                    }
                });
            })
        };
        let a = run(&|k| plain[&k]);
        let m = run(&|k| mutex.lock().unwrap()[&k]);
        let r = run(&|k| rwlock.read().unwrap()[&k]);
        println!("{threads} reader threads: Arc<HashMap> {a:.1} ns, Arc<Mutex<HashMap>> {m:.1} ns, Arc<RwLock<HashMap>> {r:.1} ns per lookup");
    }
}
