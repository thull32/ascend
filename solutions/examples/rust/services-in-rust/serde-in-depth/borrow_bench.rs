// aux: owned, borrowed, Cow and Value deserialisation of one order with 200 lines: time and allocations
use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[derive(Deserialize)]
pub struct OrderOwned {
    pub id: String,
    pub customer: String,
    pub lines: Vec<LineOwned>,
}

#[derive(Deserialize)]
pub struct LineOwned {
    pub sku: String,
    pub name: String,
    pub quantity: u32,
    pub price_cents: u64,
}

#[derive(Deserialize)]
pub struct OrderRef<'a> {
    pub id: &'a str,
    pub customer: &'a str,
    #[serde(borrow)]
    pub lines: Vec<LineRef<'a>>,
}

#[derive(Deserialize)]
pub struct LineRef<'a> {
    pub sku: &'a str,
    pub name: &'a str,
    pub quantity: u32,
    pub price_cents: u64,
}

#[derive(Deserialize)]
pub struct OrderCow<'a> {
    #[serde(borrow)]
    pub id: Cow<'a, str>,
    #[serde(borrow)]
    pub customer: Cow<'a, str>,
    #[serde(borrow)]
    pub lines: Vec<LineCow<'a>>,
}

#[derive(Deserialize)]
pub struct LineCow<'a> {
    #[serde(borrow)]
    pub sku: Cow<'a, str>,
    #[serde(borrow)]
    pub name: Cow<'a, str>,
    pub quantity: u32,
    pub price_cents: u64,
}

fn payload(escaped_every: usize) -> String {
    let lines: Vec<String> = (0..200)
        .map(|i| {
            let name = if escaped_every > 0 && i % escaped_every == 0 {
                format!(r#"Mug \"Classic\" no. {i}"#)
            } else {
                format!("Mug Classic no. {i}")
            };
            format!(
                r#"{{"sku": "AB-{i:04}", "name": "{name}", "quantity": {}, "price_cents": {}}}"#,
                i % 5 + 1,
                1000 + i
            )
        })
        .collect();
    format!(
        r#"{{"id": "ord_01JD8X", "customer": "cus_7781", "lines": [{}]}}"#,
        lines.join(", ")
    )
}

fn measure<F: Fn(&str)>(label: &str, json: &str, parse: F) {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    parse(json);
    let allocations = ALLOCATIONS.load(Ordering::Relaxed) - before;
    let mut best = Duration::MAX;
    for _ in 0..9 {
        let started = Instant::now();
        for _ in 0..1_000 {
            parse(black_box(json));
        }
        best = best.min(started.elapsed() / 1_000);
    }
    println!("  {label:<26} {best:>9.2?}  {allocations:>4} allocations");
}

fn owned<T: DeserializeOwned>(json: &str) {
    black_box(serde_json::from_str::<T>(json).unwrap());
}

fn main() {
    for (title, every) in [("no escapes", 0), ("one name in ten escaped", 10)] {
        let json = payload(every);
        println!("{title} ({} bytes):", json.len());
        measure("String fields", &json, owned::<OrderOwned>);
        measure("&str fields", &json, |j| {
            match serde_json::from_str::<OrderRef>(j) {
                Ok(o) => drop(black_box(o)),
                Err(e) => drop(black_box(e)),
            }
        });
        measure("Cow<str> with borrow", &json, |j| {
            black_box(serde_json::from_str::<OrderCow>(j).unwrap());
        });
        measure("serde_json::Value", &json, owned::<serde_json::Value>);
    }
}
