use std::collections::HashMap;
use std::sync::Arc;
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

pub async fn on_request(cache: &Arc<PriceCache>, sku: &str) {
    // The task owns what it uses: a clone of the Arc and its own String.
    let cache = Arc::clone(cache);
    let sku = sku.to_owned();
    tokio::spawn(async move { cache.warm(&sku).await });
}

#[tokio::main]
async fn main() {
    let cache = Arc::new(PriceCache { prices: HashMap::new() });
    on_request(&cache, "A-1").await;
}
