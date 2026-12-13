// aux: bounds checks in assembly and the histogram timings (cargo rustc --release -- --emit asm)
#[inline(never)]
pub fn dot_indexed(a: &[u64], b: &[u64]) -> u64 {
    let mut total = 0;
    for i in 0..a.len() {
        total += a[i] * b[i];
    }
    total
}

#[inline(never)]
pub fn dot_resliced(a: &[u64], b: &[u64]) -> u64 {
    let b = &b[..a.len()];
    let mut total = 0;
    for i in 0..a.len() {
        total += a[i] * b[i];
    }
    total
}

#[inline(never)]
pub fn dot_zipped(a: &[u64], b: &[u64]) -> u64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[inline(never)]
pub fn histogram_slice(data: &[u8], counts: &mut [u64]) {
    for &b in data {
        counts[usize::from(b)] += 1;
    }
}

#[inline(never)]
pub fn histogram_asserted(data: &[u8], counts: &mut [u64]) {
    assert!(counts.len() >= 256);
    for &b in data {
        counts[usize::from(b)] += 1;
    }
}

#[inline(never)]
pub fn histogram_array(data: &[u8], counts: &mut [u64; 256]) {
    for &b in data {
        counts[usize::from(b)] += 1;
    }
}

use std::hint::black_box;
use std::time::Instant;

fn main() {
    let mut seed: u64 = 7;
    let data: Vec<u8> = (0..10_000_000)
        .map(|_| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 56) as u8
        })
        .collect();
    let time = |name: &str, f: &dyn Fn()| {
        let mut t: Vec<f64> = (0..15)
            .map(|_| {
                let s = Instant::now();
                f();
                s.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        t.sort_by(f64::total_cmp);
        println!("{name}: median {:.2} ms", t[7]);
    };
    time("slice", &|| {
        let mut c = vec![0u64; 256];
        histogram_slice(black_box(&data), &mut c);
        black_box(c);
    });
    time("asserted", &|| {
        let mut c = vec![0u64; 256];
        histogram_asserted(black_box(&data), &mut c);
        black_box(c);
    });
    time("array", &|| {
        let mut c = [0u64; 256];
        histogram_array(black_box(&data), &mut c);
        black_box(c);
    });
}
