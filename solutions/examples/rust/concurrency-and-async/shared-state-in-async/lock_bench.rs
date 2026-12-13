// aux: lock/unlock cost of std, parking_lot and tokio mutexes, and an actor round trip
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{mpsc, oneshot};

const N: u64 = 1_000_000;

fn per_op(start: Instant, ops: u64) -> f64 {
    start.elapsed().as_nanos() as f64 / ops as f64
}

enum Msg {
    Add(u64, oneshot::Sender<u64>),
}

fn spawn_actor() -> mpsc::Sender<Msg> {
    let (tx, mut rx) = mpsc::channel::<Msg>(64);
    tokio::spawn(async move {
        let mut total = 0u64;
        while let Some(Msg::Add(n, reply)) = rx.recv().await {
            total += n;
            let _ = reply.send(total);
        }
    });
    tx
}

async fn actor_add(tx: &mpsc::Sender<Msg>, n: u64) -> u64 {
    let (reply, rx) = oneshot::channel();
    tx.send(Msg::Add(n, reply)).await.expect("actor alive");
    rx.await.expect("actor replies")
}

async fn contended(tasks: u64, label: &str, work: impl Fn() -> tokio::task::JoinHandle<()>) {
    let start = Instant::now();
    let handles: Vec<_> = (0..tasks).map(|_| work()).collect();
    for h in handles {
        h.await.unwrap();
    }
    println!("{label:<44} {:>7.1} ns/op", per_op(start, N));
}

fn main() {
    // Uncontended: one thread, nobody else wants the lock.
    let m = std::sync::Mutex::new(0u64);
    let t = Instant::now();
    for i in 0..N {
        *m.lock().unwrap() += black_box(i);
    }
    println!("{:<44} {:>7.1} ns/op", "uncontended std::sync::Mutex", per_op(t, N));

    let m = parking_lot::Mutex::new(0u64);
    let t = Instant::now();
    for i in 0..N {
        *m.lock() += black_box(i);
    }
    println!("{:<44} {:>7.1} ns/op", "uncontended parking_lot::Mutex", per_op(t, N));

    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    rt.block_on(async {
        let m = tokio::sync::Mutex::new(0u64);
        let t = Instant::now();
        for i in 0..N {
            *m.lock().await += black_box(i);
        }
        println!("{:<44} {:>7.1} ns/op", "uncontended tokio::sync::Mutex", per_op(t, N));
    });

    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    rt.block_on(async {
        let tx = spawn_actor();
        let t = Instant::now();
        for i in 0..N / 10 {
            black_box(actor_add(&tx, i).await);
        }
        println!("{:<44} {:>7.1} ns/op", "actor round trip, current-thread runtime", per_op(t, N / 10));
    });

    // Contended: 4 tasks on 4 worker threads, each doing N/4 increments.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
    rt.block_on(async {
        let m = Arc::new(std::sync::Mutex::new(0u64));
        contended(4, "4 tasks, 4 workers: std::sync::Mutex", || {
            let m = m.clone();
            tokio::spawn(async move {
                for i in 0..N / 4 {
                    *m.lock().unwrap() += black_box(i);
                }
            })
        })
        .await;
        let m = Arc::new(parking_lot::Mutex::new(0u64));
        contended(4, "4 tasks, 4 workers: parking_lot::Mutex", || {
            let m = m.clone();
            tokio::spawn(async move {
                for i in 0..N / 4 {
                    *m.lock() += black_box(i);
                }
            })
        })
        .await;
        let m = Arc::new(tokio::sync::Mutex::new(0u64));
        contended(4, "4 tasks, 4 workers: tokio::sync::Mutex", || {
            let m = m.clone();
            tokio::spawn(async move {
                for i in 0..N / 4 {
                    *m.lock().await += black_box(i);
                }
            })
        })
        .await;
        let tx = spawn_actor();
        let start = Instant::now();
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let tx = tx.clone();
                tokio::spawn(async move {
                    for i in 0..N / 40 {
                        black_box(actor_add(&tx, i).await);
                    }
                })
            })
            .collect();
        for h in handles {
            h.await.unwrap();
        }
        println!("{:<44} {:>7.1} ns/op", "4 tasks, 4 workers: actor round trip", per_op(start, N / 10));
    });
}
