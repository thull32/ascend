use std::sync::Arc;

use tokio::sync::{broadcast, watch};

#[derive(Debug)]
pub struct Config {
    pub max_upload_mb: u32,
}

#[tokio::main]
async fn main() {
    // broadcast: every subscriber sees every message, if it keeps up.
    let (events, mut slow) = broadcast::channel::<u32>(4);
    for n in 1..=6 {
        events.send(n).expect("there is a subscriber");
    }
    for _ in 0..4 {
        println!("slow subscriber: {:?}", slow.recv().await);
    }
    drop(slow);
    println!("send with no subscribers: {:?}", events.send(7));

    // watch: only the latest value; a reader that was busy skips the middle.
    let (config_tx, mut config_rx) = watch::channel(Arc::new(Config { max_upload_mb: 10 }));
    for mb in [20, 30, 40] {
        config_tx.send_replace(Arc::new(Config { max_upload_mb: mb }));
    }
    config_rx.changed().await.expect("sender alive");
    let current = Arc::clone(&config_rx.borrow_and_update()); // clone the Arc, release the lock
    println!("config reader sees: {current:?}");
    println!("changed again? {:?}", config_rx.has_changed());
}
