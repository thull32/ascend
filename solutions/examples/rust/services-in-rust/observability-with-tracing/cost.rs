// aux: what a disabled event, an enabled JSON line and an interpolated message cost
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use tracing::{debug, info};
use tracing_subscriber::EnvFilter;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const N: u64 = 1_000_000;

fn measure(name: &str, f: impl Fn()) {
    let mut best = f64::MAX;
    let mut allocs = 0;
    for _ in 0..3 {
        let a0 = ALLOCS.load(Ordering::Relaxed);
        let t0 = Instant::now();
        for _ in 0..N {
            f();
        }
        let ns = t0.elapsed().as_nanos() as f64 / N as f64;
        best = best.min(ns);
        allocs = (ALLOCS.load(Ordering::Relaxed) - a0) / N;
    }
    println!("{name:<48} {best:>7.1} ns  {allocs} allocations");
}

fn main() {
    let (order, user) = (black_box(42u64), black_box(7u64));
    let json = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .flatten_event(true)
        .with_env_filter(EnvFilter::new("info"))
        .with_writer(std::io::sink)
        .finish();
    tracing::subscriber::with_default(json, || {
        measure("debug!, filtered out by EnvFilter(info)", || {
            debug!(order_id = order, user_id = user, "order loaded")
        });
        measure("info!, fields, JSON line", || {
            info!(order_id = order, user_id = user, "order loaded")
        });
        measure("info!, values interpolated, JSON line", || {
            info!("order {order} loaded for user {user}")
        });
        let span = tracing::info_span!("request", method = "GET", request_id = "c65cdeae");
        span.in_scope(|| {
            measure("info!, fields, JSON line, inside a span", || {
                info!(order_id = order, user_id = user, "order loaded")
            })
        });
    });
    let compact = tracing_subscriber::fmt()
        .compact()
        .with_env_filter(EnvFilter::new("info"))
        .with_writer(std::io::sink)
        .finish();
    tracing::subscriber::with_default(compact, || {
        measure("info!, fields, compact text line", || {
            info!(order_id = order, user_id = user, "order loaded")
        });
    });
    measure("info!, no subscriber installed", || {
        info!(order_id = order, user_id = user, "order loaded")
    });
}
