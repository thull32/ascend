use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::sleep;

/// Collects messages for at most 50 ms in total, however many arrive.
async fn collect_batch(rx: &mut mpsc::Receiver<u32>) -> Vec<u32> {
    let mut batch = Vec::new();
    let mut deadline = std::pin::pin!(sleep(Duration::from_millis(50)));
    loop {
        tokio::select! {
            Some(n) = rx.recv() => batch.push(n),
            () = &mut deadline => break,
        }
    }
    batch
}

#[tokio::main(flavor = "current_thread", start_paused = true)]
async fn main() {
    let (tx, mut rx) = mpsc::channel(8);
    tokio::spawn(async move {
        for n in 0.. {
            if tx.send(n).await.is_err() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
    });
    println!("{:?}", collect_batch(&mut rx).await);
}
