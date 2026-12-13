// aux: cost per call of an async trait method: static dispatch, async-trait (boxed), and through dyn
use std::future::Future;
use std::hint::black_box;
use std::pin::Pin;
use std::time::Instant;

const N: u64 = 10_000_000;

// 1. Native async fn in a trait, called through a generic: static dispatch, no allocation.
trait Lookup {
    async fn price(&self, sku: u64) -> u64;
}

struct Table(u64);

impl Lookup for Table {
    async fn price(&self, sku: u64) -> u64 {
        sku.wrapping_mul(self.0)
    }
}

async fn sum_static<L: Lookup>(l: &L) -> u64 {
    let mut total = 0u64;
    for i in 0..N {
        total = total.wrapping_add(l.price(black_box(i)).await);
    }
    total
}

// 2. The same through #[async_trait]: every call returns Pin<Box<dyn Future + Send>>.
#[async_trait::async_trait]
trait BoxedLookup {
    async fn price(&self, sku: u64) -> u64;
}

#[async_trait::async_trait]
impl BoxedLookup for Table {
    async fn price(&self, sku: u64) -> u64 {
        sku.wrapping_mul(self.0)
    }
}

async fn sum_boxed_generic<L: BoxedLookup>(l: &L) -> u64 {
    let mut total = 0u64;
    for i in 0..N {
        total = total.wrapping_add(l.price(black_box(i)).await);
    }
    total
}

async fn sum_boxed_dyn(l: &dyn BoxedLookup) -> u64 {
    let mut total = 0u64;
    for i in 0..N {
        total = total.wrapping_add(l.price(black_box(i)).await);
    }
    total
}

// 3. Just the allocation: Box::pin an already-ready future and await it.
async fn sum_box_pin_only() -> u64 {
    let mut total = 0u64;
    for i in 0..N {
        let fut: Pin<Box<dyn Future<Output = u64> + Send>> = Box::pin(async move { black_box(i) });
        total = total.wrapping_add(fut.await);
    }
    total
}

fn time(label: &str, rt: &tokio::runtime::Runtime, f: impl Future<Output = u64>) {
    let start = Instant::now();
    let total = rt.block_on(f);
    let ns = start.elapsed().as_nanos() as f64 / N as f64;
    println!("{label:<46} {ns:>6.2} ns/call  (checksum {})", total % 1000);
}

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let table = Table(black_box(7));
    time("async fn in trait, generic (static)", &rt, sum_static(&table));
    time("#[async_trait], generic", &rt, sum_boxed_generic(&table));
    time("#[async_trait], &dyn BoxedLookup", &rt, sum_boxed_dyn(&table));
    time("Box::pin of a ready future only", &rt, sum_box_pin_only());
}
