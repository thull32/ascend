use std::time::Duration;

#[derive(Debug)]
pub struct Card {
    pub number: String,
    pub cvc: String,
}

#[tracing::instrument(err)]
async fn charge(user_id: u64, card: Card, cents: u64) -> Result<(), String> {
    tracing::info!("charging user {} {} cents", user_id, cents);
    tokio::time::sleep(Duration::from_millis(10)).await;
    Err("payment gateway timed out".to_string())
}

async fn checkout(order_id: u64, user_id: u64) {
    let span = tracing::info_span!("checkout", order_id);
    let _guard = span.enter();
    let card = Card {
        number: "4242424242424242".to_string(),
        cvc: "123".to_string(),
    };
    if let Err(e) = charge(user_id, card, 2500).await {
        tracing::error!("charge failed for order {}: {}", order_id, e);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    tracing_subscriber::fmt()
        .without_time()
        .with_target(false)
        .with_ansi(false)
        .init();
    let a = tokio::spawn(checkout(1001, 77));
    let b = tokio::spawn(checkout(1002, 78));
    let _ = tokio::join!(a, b);
}
