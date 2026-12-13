use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub url: String,
    pub bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchError(pub String);

/// Stands in for an HTTP client. A fetch takes 10 ms; URLs containing "missing" fail.
/// It also counts fetches in flight, so tests can check the limit.
#[derive(Clone, Default)]
pub struct Client {
    in_flight: Arc<AtomicUsize>,
    most_in_flight: Arc<AtomicUsize>,
}

impl Client {
    pub async fn get(&self, url: &str) -> Result<Page, FetchError> {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_in_flight.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(10)).await;
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if url.contains("missing") {
            Err(FetchError(format!("404 for {url}")))
        } else {
            Ok(Page {
                url: url.to_string(),
                bytes: url.len() * 100,
            })
        }
    }

    /// The most fetches that were ever in flight at once.
    pub fn most_in_flight(&self) -> usize {
        self.most_in_flight.load(Ordering::SeqCst)
    }
}

/// Fetches every URL with at most `limit` requests in flight, and returns the
/// results in the same order as `urls`.
pub async fn fetch_all(
    client: &Client,
    urls: Vec<String>,
    limit: usize,
) -> Vec<Result<Page, FetchError>> {
    use futures::stream::{self, StreamExt};

    stream::iter(urls)
        .map(|url| async move { client.get(&url).await })
        .buffered(limit)
        .collect()
        .await
}
