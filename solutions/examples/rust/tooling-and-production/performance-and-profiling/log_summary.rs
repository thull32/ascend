// aux: the worked example's timings and allocation counts, one variant per step
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Stats {
    pub requests: u64,
    pub errors: u64,
    pub bytes: u64,
    pub total_ms: f64,
}

impl Stats {
    fn add(&mut self, status: u16, bytes: u64, ms: f64) {
        self.requests += 1;
        self.errors += u64::from(status >= 500);
        self.bytes += bytes;
        self.total_ms += ms;
    }
}

/// Step 0: the transliterated Python.
pub fn summarize_v0(log: &str) -> Vec<(String, Stats)> {
    let mut stats: HashMap<String, Stats> = HashMap::new();
    for line in log.lines().map(|l| l.to_string()) {
        let fields: Vec<String> = line.split_whitespace().map(|s| s.to_string()).collect();
        if fields.len() != 6 {
            continue;
        }
        let key = format!("{} {}", fields[1], fields[2]);
        let status: u16 = fields[3].parse().unwrap_or(0);
        let bytes: u64 = fields[4].parse().unwrap_or(0);
        let ms: f64 = fields[5].parse().unwrap_or(0.0);
        stats.entry(key).or_default().add(status, bytes, ms);
    }
    let mut out: Vec<(String, Stats)> = stats.into_iter().collect();
    out.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then(a.0.cmp(&b.0)));
    out
}

/// Step 1: borrow the line and its fields; the key is still formatted.
pub fn summarize_v1(log: &str) -> Vec<(String, Stats)> {
    let mut stats: HashMap<String, Stats> = HashMap::new();
    for line in log.lines() {
        let mut fields = line.split_whitespace().skip(1); // the timestamp
        let (Some(method), Some(path), Some(status), Some(bytes), Some(ms), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        let key = format!("{method} {path}");
        stats.entry(key).or_default().add(
            status.parse().unwrap_or(0),
            bytes.parse().unwrap_or(0),
            ms.parse().unwrap_or(0.0),
        );
    }
    let mut out: Vec<(String, Stats)> = stats.into_iter().collect();
    out.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then(a.0.cmp(&b.0)));
    out
}

/// Step 2: the map borrows its keys from the log; owned strings only at the end.
pub fn summarize_v2(log: &str) -> Vec<(String, Stats)> {
    let mut stats: HashMap<(&str, &str), Stats> = HashMap::new();
    for line in log.lines() {
        let mut fields = line.split_whitespace().skip(1); // the timestamp
        let (Some(method), Some(path), Some(status), Some(bytes), Some(ms), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        stats.entry((method, path)).or_default().add(
            status.parse().unwrap_or(0),
            bytes.parse().unwrap_or(0),
            ms.parse().unwrap_or(0.0),
        );
    }
    let mut out: Vec<(String, Stats)> = stats
        .into_iter()
        .map(|((method, path), s)| (format!("{method} {path}"), s))
        .collect();
    out.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then(a.0.cmp(&b.0)));
    out
}

/// FxHash, the multiply-and-rotate hash rustc uses (the `rustc-hash` crate), in a few lines.
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

impl FxHasher {
    const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(Self::SEED);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.add(u64::from_le_bytes(chunk.try_into().unwrap()));
        }
        for &b in chunks.remainder() {
            self.add(u64::from(b));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    fn finish(&self) -> u64 {
        self.hash
    }
}

type FxBuild = BuildHasherDefault<FxHasher>;

/// Step 3: step 2 with a fast, non-DoS-resistant hasher.
pub fn summarize_v3(log: &str) -> Vec<(String, Stats)> {
    let mut stats: HashMap<(&str, &str), Stats, FxBuild> = HashMap::default();
    for line in log.lines() {
        let mut fields = line.split_whitespace().skip(1); // the timestamp
        let (Some(method), Some(path), Some(status), Some(bytes), Some(ms), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        stats.entry((method, path)).or_default().add(
            status.parse().unwrap_or(0),
            bytes.parse().unwrap_or(0),
            ms.parse().unwrap_or(0.0),
        );
    }
    let mut out: Vec<(String, Stats)> = stats
        .into_iter()
        .map(|((method, path), s)| (format!("{method} {path}"), s))
        .collect();
    out.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then(a.0.cmp(&b.0)));
    out
}

/// Step 4: step 3 splitting on the one ASCII space the format uses.
pub fn summarize_v4(log: &str) -> Vec<(String, Stats)> {
    let mut stats: HashMap<(&str, &str), Stats, FxBuild> = HashMap::default();
    for line in log.lines() {
        let mut fields = line.split(' ').skip(1); // the timestamp
        let (Some(method), Some(path), Some(status), Some(bytes), Some(ms), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        stats.entry((method, path)).or_default().add(
            status.parse().unwrap_or(0),
            bytes.parse().unwrap_or(0),
            ms.parse().unwrap_or(0.0),
        );
    }
    let mut out: Vec<(String, Stats)> = stats
        .into_iter()
        .map(|((method, path), s)| (format!("{method} {path}"), s))
        .collect();
    out.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then(a.0.cmp(&b.0)));
    out
}

fn synthetic_log(lines: usize) -> String {
    let paths = [
        "/api/lessons",
        "/api/progress",
        "/api/review/next",
        "/api/me",
        "/healthz",
        "/api/problems/two-sum",
        "/api/quizzes/answer",
        "/api/coach/stream",
    ];
    let methods = ["GET", "GET", "GET", "POST"];
    let mut seed: u64 = 42;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        seed >> 33
    };
    let mut log = String::with_capacity(lines * 80);
    for i in 0..lines {
        let p = paths[(next() % paths.len() as u64) as usize];
        let m = methods[(next() % 4) as usize];
        let status = if next() % 50 == 0 { 503 } else { 200 };
        let bytes = next() % 20_000;
        let ms = (next() % 50_000) as f64 / 100.0;
        use std::fmt::Write;
        writeln!(
            log,
            "2026-12-01T10:{:02}:{:02}Z {m} {p} {status} {bytes} {ms:.2}",
            (i / 60) % 60,
            i % 60
        )
        .unwrap();
    }
    log
}

fn measure(name: &str, f: fn(&str) -> Vec<(String, Stats)>, log: &str, lines: usize) {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let out = black_box(f(black_box(log)));
    let allocs = ALLOCATIONS.load(Ordering::Relaxed) - before;
    let mut times = Vec::new();
    for _ in 0..15 {
        let t = Instant::now();
        black_box(f(black_box(log)));
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "{name}: median {:.1} ms, min {:.1} ms, {:.1} allocations per line, {} keys",
        times[times.len() / 2],
        times[0],
        allocs as f64 / lines as f64,
        out.len()
    );
}

/// A numeric kernel for the debug-versus-release comparison.
pub fn sum_of_squares(values: &[u32]) -> u64 {
    values.iter().map(|&v| u64::from(v) * u64::from(v)).sum()
}

fn kernel() {
    let values: Vec<u32> = (0..10_000_000u32).map(|i| i % 1000).collect();
    let mut times = Vec::new();
    for _ in 0..9 {
        let t = Instant::now();
        black_box(sum_of_squares(black_box(&values)));
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "sum_of_squares over 10M u32: median {:.2} ms",
        times[times.len() / 2]
    );
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("kernel") {
        kernel();
        return;
    }
    let lines = 80_000;
    let log = synthetic_log(lines);
    println!("{} lines, {:.1} MB", lines, log.len() as f64 / 1e6);
    assert_eq!(summarize_v0(&log), summarize_v3(&log));
    assert_eq!(summarize_v0(&log), summarize_v4(&log));
    let which = std::env::args().nth(1).unwrap_or_default();
    for (name, f) in [
        ("v0", summarize_v0 as fn(&str) -> Vec<(String, Stats)>),
        ("v1", summarize_v1),
        ("v2", summarize_v2),
        ("v3", summarize_v3),
        ("v4", summarize_v4),
    ] {
        if which.is_empty() || which == name {
            measure(name, f, &log, lines);
        }
    }
}
