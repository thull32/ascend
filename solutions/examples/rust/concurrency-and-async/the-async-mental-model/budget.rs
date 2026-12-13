// aux: Tokio's cooperative budget on and off, against a ticking task
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::coop::unconstrained;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep};

/// Sums a channel that is already full: every `recv` is ready at once.
async fn drain(mut rx: mpsc::UnboundedReceiver<u64>) -> u64 {
    let mut total = 0u64;
    while let Some(v) = rx.recv().await {
        total = total.wrapping_add(v);
    }
    total
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let ticks = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&ticks);
    tokio::spawn(async move {
        let mut tick = interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            counter.fetch_add(1, Ordering::Relaxed);
        }
    });
    tokio::task::yield_now().await; // let the ticker start

    for budget in [true, false] {
        let (tx, rx) = mpsc::unbounded_channel();
        for i in 0..5_000_000u64 {
            tx.send(i).unwrap();
        }
        drop(tx);
        sleep(Duration::from_millis(15)).await; // let the ticker catch up
        let (t0, before) = (Instant::now(), ticks.load(Ordering::Relaxed));
        let drained = if budget {
            tokio::spawn(drain(rx))
        } else {
            tokio::spawn(unconstrained(drain(rx))) // opt out of the budget
        };
        drained.await.unwrap();
        println!(
            "budget {}: drained in {} ms; 10 ms ticks that ran meanwhile: {}",
            if budget { "on " } else { "off" },
            t0.elapsed().as_millis(),
            ticks.load(Ordering::Relaxed) - before
        );
    }
}
