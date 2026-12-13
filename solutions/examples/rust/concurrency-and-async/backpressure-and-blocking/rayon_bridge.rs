use tokio::sync::oneshot;

/// CPU-heavy and synchronous: think image resizing, a big JSON diff, a report.
fn checksum(data: &[u8]) -> u64 {
    data.iter()
        .fold(0xcbf29ce484222325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
}

/// Runs `checksum` on rayon's pool and awaits the answer without blocking a Tokio worker.
async fn checksum_off_runtime(data: Vec<u8>) -> u64 {
    let (tx, rx) = oneshot::channel();
    rayon::spawn(move || {
        // If the caller was cancelled, nobody is listening: ignore the error.
        let _ = tx.send(checksum(&data));
    });
    rx.await.expect("the rayon job panicked")
}

#[tokio::main]
async fn main() {
    let data = vec![7u8; 64 * 1024 * 1024];
    println!("{:x}", checksum_off_runtime(data).await);
}
