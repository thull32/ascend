use std::time::Duration;

use futures::stream::{self, StreamExt};
use tokio::time::Instant;

async fn fetch(id: u64) -> u64 {
    // Item 0 is slow; the others are quick.
    let ms = if id == 0 { 50 } else { 10 };
    tokio::time::sleep(Duration::from_millis(ms)).await;
    id
}

#[tokio::main(flavor = "current_thread", start_paused = true)]
async fn main() {
    let start = Instant::now();
    let in_order: Vec<u64> = stream::iter(0..6).map(fetch).buffered(3).collect().await;
    println!("buffered(3):           {in_order:?} in {:?}", start.elapsed());

    let start = Instant::now();
    let as_ready: Vec<u64> = stream::iter(0..6)
        .map(fetch)
        .buffer_unordered(3)
        .collect()
        .await;
    println!("buffer_unordered(3):   {as_ready:?} in {:?}", start.elapsed());
}
