use std::collections::HashMap;
use std::time::Duration;

pub struct PriceCache {
    prices: HashMap<String, u64>,
}

impl PriceCache {
    pub async fn warm(&self, sku: &str) {
        tokio::time::sleep(Duration::from_millis(5)).await;
        let _ = self.prices.get(sku);
    }
}

pub async fn on_request(cache: &PriceCache, sku: &str) {
    // Warm the cache in the background; do not make the request wait.
    tokio::spawn(cache.warm(sku));
}

fn main() {}
