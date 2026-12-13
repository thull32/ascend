use std::future::Future;

async fn retry<T, F, Fut>(mut op: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    for _ in 0..2 {
        if let Ok(v) = op().await {
            return Ok(v);
        }
    }
    op().await
}

#[tokio::main]
async fn main() {
    let mut log = Vec::new();
    let result = retry(|| async {
        log.push("attempt");
        if log.len() < 3 { Err("busy".to_string()) } else { Ok(log.len()) }
    })
    .await;
    println!("{result:?} after {log:?}");
}
