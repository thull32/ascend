use std::time::{Duration, Instant};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let start = Instant::now();
    let heartbeat = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        for _ in 0..6 {
            tick.tick().await;
            println!("heartbeat at {:>3} ms", start.elapsed().as_millis());
        }
    });
    tokio::time::sleep(Duration::from_millis(25)).await;
    tokio::spawn(async move {
        println!("report: generating at {} ms", start.elapsed().as_millis());
        std::thread::sleep(Duration::from_millis(100)); // stands in for 100 ms of CPU or a blocking call
        println!("report: done at {} ms", start.elapsed().as_millis());
    });
    heartbeat.await.unwrap();
}
