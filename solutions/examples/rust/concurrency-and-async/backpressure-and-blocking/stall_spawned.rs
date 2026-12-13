// aux: the buffered-stream hazard fixed by spawning each query (queries finish at 10 and 20 ms)
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, StreamExt};
use tokio::sync::Semaphore;
use tokio::time::Instant;

#[tokio::main(flavor = "current_thread", start_paused = true)]
async fn main() {
    let start = Instant::now();
    let ms = move || start.elapsed().as_millis();
    let pool = Arc::new(Semaphore::new(2)); // a connection pool of two

    let mut rows = stream::iter(0..3)
        .map(|id| {
            let pool = Arc::clone(&pool);
            tokio::spawn(async move {
                let conn = pool.acquire().await.expect("pool open");
                tokio::time::sleep(Duration::from_millis(10)).await; // the query
                println!("{:>3} ms  query {id} done, returning its connection", ms());
                drop(conn);
                id
            })
        })
        .buffered(3);

    let health = tokio::spawn({
        let pool = Arc::clone(&pool);
        async move {
            tokio::time::sleep(Duration::from_millis(15)).await;
            let _conn = pool.acquire().await.expect("pool open");
            println!("{:>3} ms  health check got a connection", ms());
        }
    });

    while let Some(joined) = rows.next().await {
        let id = joined.expect("query task");
        println!("{:>3} ms  processing row {id}", ms());
        tokio::time::sleep(Duration::from_millis(100)).await; // e.g. a call to another service
    }
    health.await.expect("health check task");
}
