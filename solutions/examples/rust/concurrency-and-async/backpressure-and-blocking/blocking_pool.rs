// aux: a two-thread blocking pool queueing five 100 ms jobs (the "Try it locally" program)
use std::time::{Duration, Instant};

fn main() {
    // A tiny blocking pool, to see what happens when it is full (the default is 512).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let start = Instant::now();
        let mut jobs = tokio::task::JoinSet::new();
        for id in 0..5 {
            jobs.spawn_blocking(move || {
                std::thread::sleep(Duration::from_millis(100)); // a synchronous call
                (id, start.elapsed().as_millis())
            });
        }
        // The async side is not blocked: this timer fires on time.
        tokio::time::sleep(Duration::from_millis(10)).await;
        println!("async task still running at {} ms", start.elapsed().as_millis());
        let mut done = jobs.join_all().await;
        done.sort();
        for (id, ms) in done {
            println!("blocking job {id} finished at {ms} ms");
        }
    });
}
