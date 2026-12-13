// aux: the cost of calling a closure generically, through a function pointer and through Box<dyn Fn>
use std::hint::black_box;
use std::time::Instant;

#[inline(never)]
fn sum_generic<F: Fn(u64) -> u64>(xs: &[u64], f: F) -> u64 {
    xs.iter().map(|&x| f(x)).sum()
}

#[inline(never)]
fn sum_fn_ptr(xs: &[u64], f: fn(u64) -> u64) -> u64 {
    xs.iter().map(|&x| f(x)).sum()
}

#[inline(never)]
fn sum_boxed(xs: &[u64], f: &dyn Fn(u64) -> u64) -> u64 {
    xs.iter().map(|&x| f(x)).sum()
}

fn scale(x: u64) -> u64 {
    x * 3 + 7
}

/// Best of `rounds`, in nanoseconds per element.
fn best(rounds: usize, n: usize, mut run: impl FnMut() -> u64) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..rounds {
        let start = Instant::now();
        let mut acc = 0;
        for _ in 0..200 {
            acc ^= black_box(run());
        }
        black_box(acc);
        let per = start.elapsed().as_nanos() as f64 / (200 * n) as f64;
        best = best.min(per);
    }
    best
}

fn main() {
    let xs: Vec<u64> = (0..10_000).collect();
    let offset = black_box(7);
    let closure = move |x: u64| x * 3 + offset;
    let pointer: fn(u64) -> u64 = black_box(scale);
    let boxed: Box<dyn Fn(u64) -> u64> = black_box(Box::new(closure));

    // black_box on the slice: otherwise the optimiser computes the sum once.
    let g = best(7, xs.len(), || sum_generic(black_box(&xs), closure));
    let p = best(7, xs.len(), || sum_fn_ptr(black_box(&xs), pointer));
    let b = best(7, xs.len(), || sum_boxed(black_box(&xs), &*boxed));
    println!("generic closure: {g:.3} ns/call");
    println!("fn pointer:      {p:.3} ns/call");
    println!("Box<dyn Fn>:     {b:.3} ns/call");
}
