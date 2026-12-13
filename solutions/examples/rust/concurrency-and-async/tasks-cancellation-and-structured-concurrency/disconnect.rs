// aux: an axum handler whose client disconnects: when its future is dropped (run with curl --max-time 0.5)
use axum::{Router, routing::get};
use std::time::Duration;
use tokio::time::Instant;

/// Prints when it is dropped before `finished` is set: the future was cancelled.
struct CancelProbe {
    t0: Instant,
    finished: bool,
}

impl Drop for CancelProbe {
    fn drop(&mut self) {
        if !self.finished {
            println!(
                "{:>5} ms  handler future dropped before it finished",
                self.t0.elapsed().as_millis()
            );
        }
    }
}

async fn report() -> &'static str {
    let t0 = Instant::now();
    let mut probe = CancelProbe {
        t0,
        finished: false,
    };
    println!("{:>5} ms  handler starts", t0.elapsed().as_millis());
    tokio::time::sleep(Duration::from_secs(2)).await; // a slow query
    println!(
        "{:>5} ms  handler finished the query",
        t0.elapsed().as_millis()
    );
    probe.finished = true;
    "done"
}

#[tokio::main]
async fn main() {
    let app = Router::new().route("/report", get(report));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:47311")
        .await
        .unwrap();
    axum::serve(listener, app).await.unwrap();
}
