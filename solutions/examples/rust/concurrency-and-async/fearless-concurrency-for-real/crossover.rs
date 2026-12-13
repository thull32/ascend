// aux: when rayon pays: a CPU-bound map at several sizes, sequential vs scoped threads vs rayon
use rayon::prelude::*;
use std::hint::black_box;
use std::thread;
use std::time::Instant;

const THREADS: usize = 4;

/// About 100 ns of arithmetic per element.
fn heavy(x: u64) -> u64 {
    let mut h = x;
    for _ in 0..64 {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
        h = h.wrapping_mul(0x2545_F491_4F6C_DD1D);
    }
    h
}

/// About a nanosecond per element.
fn light(x: u64) -> u64 {
    x.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ (x >> 7)
}

fn sequential(input: &[u64], f: fn(u64) -> u64) -> Vec<u64> {
    input.iter().map(|&x| f(x)).collect()
}

fn scoped(input: &[u64], f: fn(u64) -> u64) -> Vec<u64> {
    let mut out = vec![0; input.len()];
    let chunk = input.len().div_ceil(THREADS).max(1);
    thread::scope(|s| {
        for (inp, outp) in input.chunks(chunk).zip(out.chunks_mut(chunk)) {
            s.spawn(move || {
                for (o, &x) in outp.iter_mut().zip(inp) {
                    *o = f(x);
                }
            });
        }
    });
    out
}

fn with_rayon(input: &[u64], f: fn(u64) -> u64) -> Vec<u64> {
    input.par_iter().map(|&x| f(x)).collect()
}

fn per_call(reps: usize, mut g: impl FnMut() -> Vec<u64>) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        for _ in 0..reps {
            black_box(g());
        }
        best = best.min(t.elapsed().as_secs_f64() / reps as f64);
    }
    best
}

fn fmt(secs: f64) -> String {
    if secs < 1e-3 {
        format!("{:.1} µs", secs * 1e6)
    } else {
        format!("{:.2} ms", secs * 1e3)
    }
}

fn main() {
    rayon::ThreadPoolBuilder::new()
        .num_threads(THREADS)
        .build_global()
        .unwrap();
    for (name, f) in [("heavy", heavy as fn(u64) -> u64), ("light", light)] {
        println!(
            "{name} (~{} per element):",
            if name == "heavy" { "100 ns" } else { "1 ns" }
        );
        println!(
            "{:>10} {:>12} {:>12} {:>12}",
            "n", "sequential", "scoped x4", "rayon x4"
        );
        for n in [
            100usize, 1_000, 3_000, 10_000, 30_000, 100_000, 300_000, 1_000_000,
        ] {
            let input: Vec<u64> = (0..n as u64).collect();
            let reps = (200_000 / n).clamp(3, 1_000);
            let reps = if name == "heavy" {
                (reps / 10).max(3)
            } else {
                reps
            };
            let s = per_call(reps, || sequential(&input, f));
            let t = per_call(reps, || scoped(&input, f));
            let r = per_call(reps, || with_rayon(&input, f));
            println!("{n:>10} {:>12} {:>12} {:>12}", fmt(s), fmt(t), fmt(r));
        }
    }
}
