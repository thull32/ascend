// aux: what a Tokio task costs: heap bytes per parked task, spawn time, spawn-and-join round trips
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use tokio::sync::Semaphore;

struct Counting;
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        ALLOCATED.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const N: usize = 100_000;

async fn parked(gate: Arc<Semaphore>) {
    drop(gate.acquire().await.unwrap());
}

async fn parked_with_buffer(gate: Arc<Semaphore>) -> u8 {
    let buf = [7u8; 1024]; // alive across the .await, so part of the future
    drop(gate.acquire().await.unwrap());
    buf[0]
}

async fn measure(
    label: &str,
    mut spawn: impl FnMut(Arc<Semaphore>) -> tokio::task::JoinHandle<()>,
) {
    let gate = Arc::new(Semaphore::new(0));
    let before = ALLOCATED.load(Ordering::Relaxed);
    let t = Instant::now();
    let handles: Vec<_> = (0..N).map(|_| spawn(Arc::clone(&gate))).collect();
    let spawn_ns = t.elapsed().as_nanos() as f64 / N as f64;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await; // let them all park
    let bytes = (ALLOCATED.load(Ordering::Relaxed) - before - N * 8) as f64 / N as f64;
    gate.add_permits(N);
    for h in handles {
        h.await.unwrap();
    }
    println!("{label:<44} {bytes:>6.0} bytes/task  {spawn_ns:>5.0} ns/spawn");
}

fn main() {
    println!(
        "size_of_val: parked {} bytes, parked_with_buffer {} bytes",
        std::mem::size_of_val(&parked(Arc::new(Semaphore::new(0)))),
        std::mem::size_of_val(&parked_with_buffer(Arc::new(Semaphore::new(0))))
    );
    for (name, rt) in [
        (
            "current_thread",
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ),
        (
            "multi_thread x4",
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
                .unwrap(),
        ),
    ] {
        println!("{name}:");
        rt.block_on(async {
            for _ in 0..2 {
                measure("  100,000 tasks parked on a semaphore", |n| {
                    tokio::spawn(parked(n))
                })
                .await;
                measure("  ... each holding 1 KiB across the await", |n| {
                    tokio::spawn(async move {
                        parked_with_buffer(n).await;
                    })
                })
                .await;
            }
            let t = Instant::now();
            for _ in 0..N {
                tokio::spawn(async {}).await.unwrap();
            }
            println!(
                "  spawn + await an empty task, from block_on: {:.0} ns",
                t.elapsed().as_nanos() as f64 / N as f64
            );
            let per = tokio::spawn(async {
                let t = Instant::now();
                for _ in 0..N {
                    tokio::spawn(async {}).await.unwrap();
                }
                t.elapsed().as_nanos() as f64 / N as f64
            })
            .await
            .unwrap();
            println!("  spawn + await an empty task, from a task: {per:.0} ns");
        });
    }
}
