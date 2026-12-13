// aux: worker threads and resident memory of an idle #[tokio::main] runtime
fn status(field: &str) -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find(|l| l.starts_with(field))
        .map(|l| l.split_whitespace().skip(1).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

#[tokio::main]
async fn main() {
    // Give every worker something to do once, so each has started and run.
    let tasks: Vec<_> = (0..256)
        .map(|i| {
            tokio::spawn(async move {
                vec![i as u8; 64 * 1024]
                    .iter()
                    .map(|b| *b as u64)
                    .sum::<u64>()
            })
        })
        .collect();
    for t in tasks {
        t.await.unwrap();
    }
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    println!(
        "available_parallelism={cores} TOKIO_WORKER_THREADS={:?} threads={} VmRSS={}",
        std::env::var("TOKIO_WORKER_THREADS").ok(),
        status("Threads:"),
        status("VmRSS:")
    );
}
