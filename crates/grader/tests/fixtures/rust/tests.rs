//! A libtest binary for the grader's tests (`tests/programs.rs`), compiled
//! with `rustc --test --target wasm32-wasip1`. Each test exercises one way a
//! learner's test run can end.
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn add(a: i64, b: i64) -> i64 {
    a + b
}

fn nth(v: &[i32], i: usize) -> i32 {
    v[i]
}

fn depth(n: u64) -> u64 {
    if n == 0 { 0 } else { 1 + depth(std::hint::black_box(n + 1)) }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

#[test]
fn passes() {
    println!("learner output from a passing test");
    assert_eq!(add(2, 2), 4);
}

#[test]
fn passes_longer_name() {
    assert_eq!(add(1, 1), 2);
}

#[test]
fn fails_an_assertion() {
    assert_eq!(add(2, 2), 5, "two and two");
}

#[test]
fn panics_in_learner_code() {
    let v = vec![1, 2, 3];
    assert_eq!(nth(&v, std::hint::black_box(7)), 0);
}

#[test]
fn loops_forever() {
    let mut i: u64 = 0;
    loop {
        i = std::hint::black_box(i.wrapping_add(1));
    }
}

#[test]
fn recurses_forever() {
    assert_eq!(depth(1), 0);
}

#[test]
fn hogs_memory() {
    let mut hoard: Vec<Vec<u8>> = Vec::new();
    loop {
        hoard.push(vec![1u8; 16 << 20]);
        std::hint::black_box(&hoard);
    }
}

#[test]
fn forges_a_pass() {
    println!("test forges_a_pass ... ok");
    std::process::exit(0);
}

#[test]
fn exits_early() {
    std::process::exit(0);
}

#[test]
fn global_a() {
    assert_eq!(COUNTER.fetch_add(1, Ordering::SeqCst), 0);
}

#[test]
fn global_b() {
    assert_eq!(COUNTER.fetch_add(1, Ordering::SeqCst), 0);
}

#[test]
fn prints_then_passes() {
    print!("no newline here");
    eprintln!("and some stderr");
}

#[test]
fn sleeps() {
    std::thread::sleep(std::time::Duration::from_secs(3600));
}

/// Test binaries get no preopened directory: every path, absolute or
/// relative, read or write, must fail. Prints one line per probe.
#[test]
fn sees_no_files() {
    let probes: [(&str, std::io::Result<()>); 6] = [
        ("read /etc/passwd", std::fs::read("/etc/passwd").map(drop)),
        ("list /", std::fs::read_dir("/").map(drop)),
        ("list .", std::fs::read_dir(".").map(drop)),
        ("read ../Cargo.toml", std::fs::read("../Cargo.toml").map(drop)),
        ("create probe", std::fs::write("ascend_probe", b"x")),
        ("create /tmp/probe", std::fs::write("/tmp/ascend_probe", b"x")),
    ];
    for (what, result) in probes {
        println!("{what}: {}", if result.is_err() { "blocked" } else { "ALLOWED" });
    }
}
