// aux: a task that never awaits starves a heartbeat on the current-thread runtime
use std::time::Duration;
use tokio::time::{Instant, interval, sleep};

/// About 100 ns of arithmetic: one "row" of a report.
fn score(row: u64) -> u64 {
    let mut h = row | 1;
    for _ in 0..64 {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
    }
    h
}

async fn build_report(rows: u64) -> u64 {
    (0..rows).map(score).fold(0, u64::wrapping_add) // about 60 ms of CPU, no .await
}

async fn build_report_yielding(rows: u64) -> u64 {
    let mut total = 0u64;
    for row in 0..rows {
        total = total.wrapping_add(score(row));
        if row % 10_000 == 0 {
            tokio::task::yield_now().await; // give the thread back every 10,000 rows
        }
    }
    total
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    for yielding in [false, true] {
        let t0 = Instant::now();
        let heartbeat = tokio::spawn(async move {
            let mut tick = interval(Duration::from_millis(20));
            for _ in 0..7 {
                tick.tick().await;
                println!("{:>4} ms  heartbeat", t0.elapsed().as_millis());
            }
        });
        sleep(Duration::from_millis(30)).await;
        println!(
            "{:>4} ms  report starts (yielding: {yielding})",
            t0.elapsed().as_millis()
        );
        let report = tokio::spawn(async move {
            if yielding {
                build_report_yielding(1_000_000).await
            } else {
                build_report(1_000_000).await
            }
        });
        report.await.unwrap();
        println!("{:>4} ms  report done", t0.elapsed().as_millis());
        heartbeat.await.unwrap();
        println!();
    }
}
