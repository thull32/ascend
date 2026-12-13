// aux: index loops against iterator chains and hand-written loops, in release mode
use std::hint::black_box;
use std::time::Instant;

#[inline(never)]
fn sum_index(v: &[u32]) -> u64 {
    let mut s = 0;
    for i in 0..v.len() {
        s += u64::from(v[i]);
    }
    s
}

#[inline(never)]
fn sum_iter(v: &[u32]) -> u64 {
    v.iter().map(|&x| u64::from(x)).sum()
}

#[inline(never)]
fn dot_index(a: &[u32], b: &[u32]) -> u64 {
    let mut s = 0;
    for i in 0..a.len() {
        s += u64::from(a[i]) * u64::from(b[i]);
    }
    s
}

#[inline(never)]
fn dot_index_hinted(a: &[u32], b: &[u32]) -> u64 {
    let b = &b[..a.len()]; // one check up front: now LLVM knows b.len() == a.len()
    let mut s = 0;
    for i in 0..a.len() {
        s += u64::from(a[i]) * u64::from(b[i]);
    }
    s
}

#[inline(never)]
fn dot_zip(a: &[u32], b: &[u32]) -> u64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u64::from(x) * u64::from(y))
        .sum()
}

#[inline(never)]
fn add_index(out: &mut [u32], a: &[u32], b: &[u32]) {
    for i in 0..out.len() {
        out[i] = a[i] + b[i];
    }
}

#[inline(never)]
fn add_zip(out: &mut [u32], a: &[u32], b: &[u32]) {
    for ((o, &x), &y) in out.iter_mut().zip(a).zip(b) {
        *o = x + y;
    }
}

#[inline(never)]
fn even_squares_chain(v: &[u32]) -> u64 {
    v.iter()
        .filter(|&&x| x % 2 == 0)
        .map(|&x| u64::from(x) * u64::from(x))
        .sum()
}

#[inline(never)]
fn even_squares_loop(v: &[u32]) -> u64 {
    let mut s = 0;
    for &x in v {
        if x % 2 == 0 {
            s += u64::from(x) * u64::from(x);
        }
    }
    s
}

#[inline(never)]
fn even_squares_index(v: &[u32]) -> u64 {
    let mut s = 0;
    for i in 0..v.len() {
        if v[i] % 2 == 0 {
            s += u64::from(v[i]) * u64::from(v[i]);
        }
    }
    s
}

#[inline(never)]
fn spikes_index(v: &[u32], threshold: u32) -> usize {
    let mut n = 0;
    for i in 1..v.len() {
        if v[i].saturating_sub(v[i - 1]) > threshold {
            n += 1;
        }
    }
    n
}

#[inline(never)]
fn spikes_windows(v: &[u32], threshold: u32) -> usize {
    v.windows(2)
        .filter(|w| w[1].saturating_sub(w[0]) > threshold)
        .count()
}

fn time(label: &str, n: usize, mut f: impl FnMut() -> u64) {
    let mut best = f64::MAX;
    let mut out = 0;
    for _ in 0..15 {
        let t = Instant::now();
        for _ in 0..20 {
            out = black_box(f());
        }
        best = best.min(t.elapsed().as_nanos() as f64 / 20.0 / n as f64);
    }
    println!("{label:<32} {best:>6.3} ns/element  (result {out})");
}

fn main() {
    let n = 100_000;
    let mut seed = 0x2545_f491_u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % 1000
    };
    let a: Vec<u32> = (0..n).map(|_| next()).collect();
    let b: Vec<u32> = (0..n).map(|_| next()).collect();
    let (a, b) = (black_box(a), black_box(b));

    time("sum: index loop", n, || sum_index(&a));
    time("sum: iter().sum()", n, || sum_iter(&a));
    time("dot: index loop", n, || dot_index(&a, &b));
    time("dot: index loop, b re-sliced", n, || {
        dot_index_hinted(&a, &b)
    });
    time("dot: zip", n, || dot_zip(&a, &b));
    let mut out = vec![0u32; n];
    time("add into out: index loop", n, || {
        add_index(&mut out, &a, &b);
        u64::from(out[n / 2])
    });
    time("add into out: zip", n, || {
        add_zip(&mut out, &a, &b);
        u64::from(out[n / 2])
    });
    time("even squares: chain", n, || even_squares_chain(&a));
    time("even squares: for loop", n, || even_squares_loop(&a));
    time("even squares: index loop", n, || even_squares_index(&a));
    time("spikes: index loop", n, || spikes_index(&a, 500) as u64);
    time("spikes: windows(2)", n, || spikes_windows(&a, 500) as u64);
}
