// aux: the PID 1 transcript: SIGTERM is ignored without a handler
use std::time::{Duration, Instant};

#[tokio::main]
async fn main() {
    let handle_sigterm = std::env::args().any(|a| a == "--handle-sigterm");
    println!("pid {} (handler: {handle_sigterm})", std::process::id());
    let started = Instant::now();
    if handle_sigterm {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("installing a SIGTERM handler should succeed");
        tokio::select! {
            _ = term.recv() => println!("SIGTERM after {:.1?}: draining, then exiting 0", started.elapsed()),
            () = tokio::time::sleep(Duration::from_secs(10)) => println!("no signal"),
        }
    } else {
        tokio::time::sleep(Duration::from_secs(10)).await;
        println!("still running after {:.1?}", started.elapsed());
    }
}
