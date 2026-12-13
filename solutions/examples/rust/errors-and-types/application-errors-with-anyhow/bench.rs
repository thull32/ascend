// aux: the size and construction-cost numbers in the lesson (cargo run --release; again with RUST_LIB_BACKTRACE=1)
use anyhow::Context;
use std::hint::black_box;
use std::io;
use std::time::Instant;

fn fail(i: u64) -> Result<u64, io::Error> {
    if black_box(i) < u64::MAX {
        Err(io::Error::from(io::ErrorKind::NotFound))
    } else {
        Ok(i)
    }
}
fn succeed(i: u64) -> Result<u64, io::Error> {
    if black_box(i) < u64::MAX {
        Ok(i)
    } else {
        Err(io::Error::from(io::ErrorKind::NotFound))
    }
}

fn time<F: FnMut(u64)>(name: &str, n: u64, mut f: F) {
    let mut best = f64::MAX;
    for _ in 0..3 {
        let t = Instant::now();
        for i in 0..n {
            f(i);
        }
        best = best.min(t.elapsed().as_nanos() as f64 / n as f64);
    }
    println!("{name:<55} {best:>10.1} ns");
}

fn main() {
    let n: u64 = std::env::args()
        .nth(1)
        .map(|s| s.parse().unwrap())
        .unwrap_or(200_000);
    time("io::Error returned (no anyhow)", n, |i| {
        black_box(fail(i)).ok();
    });
    time("anyhow::Error::from(io::Error)", n, |i| {
        black_box(fail(i).map_err(anyhow::Error::from)).ok();
    });
    time(".context(\"static\") on Err", n, |i| {
        black_box(fail(i).context("reading config")).ok();
    });
    time(".with_context(|| format!(..)) on Err", n, |i| {
        black_box(fail(i).with_context(|| format!("reading config {i}"))).ok();
    });
    time(".context(format!(..)) on Ok", n, |i| {
        black_box(succeed(i).context(format!("reading config {i}"))).ok();
    });
    time(".with_context(|| format!(..)) on Ok", n, |i| {
        black_box(succeed(i).with_context(|| format!("reading config {i}"))).ok();
    });
    time("Box<dyn Error+Send+Sync>::from(io::Error)", n, |i| {
        black_box(fail(i).map_err(Box::<dyn std::error::Error + Send + Sync>::from)).ok();
    });
    let t = Instant::now();
    let e = fail(1).context("reading config").unwrap_err();
    let s = format!("{e:?}");
    println!(
        "first {{:?}} format of one error: {:.1} us, {} lines",
        t.elapsed().as_nanos() as f64 / 1000.0,
        s.lines().count()
    );
    let t = Instant::now();
    let s = format!("{e:?}");
    println!(
        "second {{:?}} format: {:.1} us, {} lines",
        t.elapsed().as_nanos() as f64 / 1000.0,
        s.lines().count()
    );
    println!(
        "sizes: anyhow::Error {} Result<(),anyhow::Error> {} Result<u64,anyhow::Error> {} Box<dyn Error+Send+Sync> {} io::Error {}",
        std::mem::size_of::<anyhow::Error>(),
        std::mem::size_of::<Result<(), anyhow::Error>>(),
        std::mem::size_of::<Result<u64, anyhow::Error>>(),
        std::mem::size_of::<Box<dyn std::error::Error + Send + Sync>>(),
        std::mem::size_of::<io::Error>()
    );
}
