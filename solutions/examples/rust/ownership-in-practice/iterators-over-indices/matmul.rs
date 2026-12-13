// aux: a matrix multiply over Vec<Vec<f32>>, indexed against iterated, in release mode
use std::hint::black_box;
use std::time::Instant;

#[inline(never)]
fn matmul_index(a: &[Vec<f32>], b: &[Vec<f32>], c: &mut [Vec<f32>]) {
    let n = a.len();
    for i in 0..n {
        for k in 0..n {
            for j in 0..n {
                c[i][j] += a[i][k] * b[k][j];
            }
        }
    }
}

#[inline(never)]
fn matmul_iter(a: &[Vec<f32>], b: &[Vec<f32>], c: &mut [Vec<f32>]) {
    for (c_row, a_row) in c.iter_mut().zip(a) {
        for (&a_ik, b_row) in a_row.iter().zip(b) {
            for (c_ij, &b_kj) in c_row.iter_mut().zip(b_row) {
                *c_ij += a_ik * b_kj;
            }
        }
    }
}

fn main() {
    let n = 200;
    let m = |s: f32| -> Vec<Vec<f32>> {
        (0..n)
            .map(|i| (0..n).map(|j| ((i * j) as f32 * s) % 7.0).collect())
            .collect()
    };
    let (a, b) = (black_box(m(0.5)), black_box(m(0.25)));
    for (label, f) in [
        (
            "index",
            matmul_index as fn(&[Vec<f32>], &[Vec<f32>], &mut [Vec<f32>]),
        ),
        ("iter", matmul_iter),
    ] {
        let mut best = f64::MAX;
        let mut check = 0.0;
        for _ in 0..7 {
            let mut c = vec![vec![0.0f32; n]; n];
            let t = Instant::now();
            f(&a, &b, &mut c);
            best = best.min(t.elapsed().as_nanos() as f64 / (n * n * n) as f64);
            check = c[n / 2][n / 3];
        }
        println!("{label:<6} {best:.3} ns per multiply-add (check {check})");
    }
}
