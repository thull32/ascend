use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum CheckoutError {
    BadLine(String),
    UnknownSku(String),
}

/// The price service. Looking a price up is a network call (20 ms).
pub struct PriceService {
    prices: HashMap<String, u64>,
}

impl PriceService {
    pub fn new(prices: &[(&str, u64)]) -> Self {
        PriceService {
            prices: prices.iter().map(|(s, p)| (s.to_string(), *p)).collect(),
        }
    }

    pub async fn price_of(&self, sku: &str) -> Option<u64> {
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.prices.get(sku).copied()
    }
}

/// Parses one cart line, `"<sku> x<quantity>"`.
fn parse_line(line: &str) -> Result<(String, u64), CheckoutError> {
    let bad = || CheckoutError::BadLine(line.to_string());
    let (sku, quantity) = line.split_once(" x").ok_or_else(bad)?;
    let quantity = quantity.parse().map_err(|_| bad())?;
    Ok((sku.to_string(), quantity))
}

/// Prices one line by asking the price service.
async fn line_total(prices: &PriceService, sku: &str, quantity: u64) -> Result<u64, CheckoutError> {
    let unit = prices
        .price_of(sku)
        .await
        .ok_or_else(|| CheckoutError::UnknownSku(sku.to_string()))?;
    Ok(unit * quantity)
}

/// 10% off orders of 10,000 cents or more.
fn apply_discount(subtotal: u64) -> u64 {
    if subtotal >= 10_000 {
        subtotal - subtotal / 10
    } else {
        subtotal
    }
}

/// Formats cents as a price, `"123.45"`.
fn format_cents(cents: u64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

/// Prices a cart and returns the total to charge, formatted.
pub async fn checkout(prices: &PriceService, cart: &[&str]) -> Result<String, CheckoutError> {
    let mut subtotal = 0;
    for line in cart {
        let (sku, quantity) = parse_line(line)?;
        subtotal += line_total(prices, &sku, quantity).await?;
    }
    let total = apply_discount(subtotal);
    Ok(format_cents(total))
}
