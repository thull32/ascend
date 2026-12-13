//! The same body as a type: the shape is the schema.
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOrder {
    pub sku: String,
    pub quantity: u32,
    pub gift_note: Option<String>,
}

pub fn parse_order(body: &str) -> Result<NewOrder, serde_json::Error> {
    serde_json::from_str(body)
}

fn main() {
    for body in [
        r#"{"sku": "AB-123", "quantity": 2, "gift_note": "Happy birthday"}"#,
        r#"{"sku": "AB-123", "quantity": 4294967297}"#,
        r#"{"sku": "AB-123", "quantity": 2, "giftNote": "Happy birthday"}"#,
        r#"{"sku": "AB-123", "quantity": 2, "gift_note": 42}"#,
        r#"{"sku": "AB-123", "quantity": "2"}"#,
    ] {
        match parse_order(body) {
            Ok(order) => println!("{body}\n  -> Ok({order:?})"),
            Err(e) => println!("{body}\n  -> Err({e})"),
        }
    }
}
