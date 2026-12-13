// aux: what State<AppState> costs per request: cloning a struct of 24 Arcs against one Arc
use std::hint::black_box;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct Wide {
    services: [Arc<String>; 24],
}

#[derive(Clone)]
struct Narrow {
    inner: Arc<[Arc<String>; 24]>,
}

fn per_clone<T: Clone + Send + Sync>(value: &T, threads: usize, n: u32) -> Duration {
    let started = Instant::now();
    thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                for _ in 0..n {
                    black_box(value.clone());
                }
            });
        }
    });
    started.elapsed() / n
}

fn best<T: Clone + Send + Sync>(value: &T, threads: usize) -> Duration {
    (0..5)
        .map(|_| per_clone(value, threads, 1_000_000))
        .min()
        .unwrap()
}

fn main() {
    let services: [Arc<String>; 24] = std::array::from_fn(|i| Arc::new(format!("service {i}")));
    let wide = Wide {
        services: services.clone(),
    };
    let narrow = Narrow {
        inner: Arc::new(services),
    };
    for threads in [1, 8] {
        println!(
            "{threads} thread(s): 24 Arcs {:>9.1?}   one Arc {:>9.1?}",
            best(&wide, threads),
            best(&narrow, threads)
        );
    }
}
