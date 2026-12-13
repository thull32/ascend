use std::time::Duration;

/// Calls `op` until it succeeds, sleeping 1 s, 2 s, 4 s ... between tries.
pub async fn with_backoff<T, E>(
    attempts: u32,
    mut op: impl AsyncFnMut() -> Result<T, E>,
) -> Result<T, E> {
    let mut wait = Duration::from_secs(1);
    let mut attempt = 1;
    loop {
        match op().await {
            Err(_) if attempt < attempts => {
                tokio::time::sleep(wait).await;
                wait *= 2;
                attempt += 1;
            }
            result => return result,
        }
    }
}

fn main() {}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn backs_off_1_2_4_8_16_seconds() {
        let began = Instant::now();
        let mut calls = 0;
        let result: Result<(), &str> = with_backoff(6, async || {
            calls += 1;
            Err("unavailable")
        })
        .await;
        assert_eq!(result, Err("unavailable"));
        assert_eq!(calls, 6);
        assert_eq!(began.elapsed(), Duration::from_secs(1 + 2 + 4 + 8 + 16));
    }
}
