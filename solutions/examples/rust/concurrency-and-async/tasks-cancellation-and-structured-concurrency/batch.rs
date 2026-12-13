// aux: a batcher whose timeout restarts on every message, and the pinned-deadline version
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep};

const WINDOW: Duration = Duration::from_millis(200);

async fn batch_restarting(mut rx: mpsc::Receiver<u32>, t0: Instant) {
    let mut batch = Vec::new();
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Some(m) => batch.push(m),
                None => break,
            },
            _ = sleep(WINDOW) => { // a new 200 ms timer on every pass through the loop
                println!("{:>4} ms  flush {batch:?}", t0.elapsed().as_millis());
                batch.clear();
            }
        }
    }
    println!("{:>4} ms  final flush {batch:?}", t0.elapsed().as_millis());
}

async fn batch_pinned(mut rx: mpsc::Receiver<u32>, t0: Instant) {
    let mut batch = Vec::new();
    let deadline = sleep(WINDOW);
    tokio::pin!(deadline); // one timer, polled by reference on every pass
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Some(m) => batch.push(m),
                None => break,
            },
            () = &mut deadline => {
                println!("{:>4} ms  flush {batch:?}", t0.elapsed().as_millis());
                batch.clear();
                deadline.as_mut().reset(Instant::now() + WINDOW);
            }
        }
    }
    println!("{:>4} ms  final flush {batch:?}", t0.elapsed().as_millis());
}

async fn produce(tx: mpsc::Sender<u32>) {
    for i in 0..12 {
        sleep(Duration::from_millis(50)).await; // a message every 50 ms
        tx.send(i).await.unwrap();
    }
}

#[tokio::main]
async fn main() {
    let (tx, rx) = mpsc::channel(16);
    tokio::spawn(produce(tx));
    println!("restarting timer:");
    batch_restarting(rx, Instant::now()).await;

    let (tx, rx) = mpsc::channel(16);
    tokio::spawn(produce(tx));
    println!("pinned deadline:");
    batch_pinned(rx, Instant::now()).await;
}
