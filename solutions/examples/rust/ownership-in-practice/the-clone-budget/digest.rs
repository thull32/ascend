// aux: counts the allocations and times the clone-heavy digest against the rewritten one
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct User {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub user_id: u64,
    pub kind: String,
    pub title: String,
}

pub fn digest(user: User, events: &Vec<Event>) -> String {
    let mut lines: Vec<String> = Vec::new();
    for e in events.clone() {
        if e.user_id == user.id.clone() {
            lines.push(format!("{}: {}", e.kind.clone(), e.title.clone()));
        }
    }
    let mut sorted = lines.clone();
    sorted.sort();
    sorted.join("\n").to_string()
}

pub fn digest_reviewed(user: &User, events: &[Event]) -> String {
    let mut lines: Vec<String> = events
        .iter()
        .filter(|e| e.user_id == user.id)
        .map(|e| format!("{}: {}", e.kind, e.title))
        .collect();
    lines.sort_unstable();
    lines.join("\n")
}

/// Counts allocator calls; everything else goes to the system allocator.
struct Counting;
static CALLS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn measure(name: &str, f: impl Fn() -> String) {
    let before = CALLS.load(Ordering::Relaxed);
    black_box(f());
    let calls = CALLS.load(Ordering::Relaxed) - before;
    let mut best = f64::MAX;
    for _ in 0..20 {
        let t = Instant::now();
        black_box(f());
        best = best.min(t.elapsed().as_secs_f64() * 1e6);
    }
    println!("{name}: {calls} allocator calls, {best:.0} µs");
}

fn main() {
    let events: Vec<Event> = (0..10_000)
        .map(|i| Event {
            user_id: i % 100,
            kind: if i % 3 == 0 { "comment" } else { "like" }.to_string(),
            title: format!("Post number {i} about ownership"),
        })
        .collect();
    let user = User {
        id: 7,
        name: "ana".to_string(),
    };
    assert_eq!(digest(user.clone(), &events), digest_reviewed(&user, &events));
    measure("habit   ", || digest(user.clone(), &events));
    measure("reviewed", || digest_reviewed(&user, &events));
    println!("({} matching events of {})", events.iter().filter(|e| e.user_id == 7).count(), events.len());
    black_box(&user.name);
}
