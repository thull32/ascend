// aux: what returning Cow<str> from an escaping function saves, in allocations and time
use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn escape_replace(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

fn escape_cow(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(escape_string(text))
}

fn corpus(n: usize, dirty_every: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            if dirty_every > 0 && i % dirty_every == 0 {
                format!("Tom & Jerry <fan club {i}>")
            } else {
                format!("Ana Lopez, user number {i}")
            }
        })
        .collect()
}

fn run(label: &str, names: &[String], f: &dyn Fn(&str) -> usize) {
    let mut best = f64::MAX;
    let mut allocs = 0;
    for _ in 0..9 {
        let a0 = ALLOCS.load(Relaxed);
        let t = Instant::now();
        let mut total = 0;
        for name in names {
            total += f(black_box(name));
        }
        black_box(total);
        let ns = t.elapsed().as_nanos() as f64 / names.len() as f64;
        allocs = ALLOCS.load(Relaxed) - a0;
        best = best.min(ns);
    }
    println!(
        "{label:<34} {best:>6.1} ns/call {:>6.2} allocations/call",
        allocs as f64 / names.len() as f64
    );
}

fn main() {
    for (desc, dirty_every) in [
        ("1 in 50 needs escaping", 50),
        ("every name needs escaping", 1),
    ] {
        let names = corpus(100_000, dirty_every);
        println!("{desc}:");
        run("  three replace calls -> String", &names, &|s| {
            escape_replace(s).len()
        });
        run("  one pass -> String", &names, &|s| escape_string(s).len());
        run("  scan, then one pass -> Cow<str>", &names, &|s| {
            escape_cow(s).len()
        });
    }
}
