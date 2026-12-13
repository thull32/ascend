//! The first-month port of `json.loads` and dictionary lookups.
use serde_json::Value;

#[derive(Debug)]
pub struct NewOrder {
    pub sku: String,
    pub quantity: u32,
    pub gift_note: Option<String>,
}

pub fn parse_order(body: &str) -> Result<NewOrder, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let sku = v["sku"].as_str().ok_or("sku is required")?.to_string();
    let quantity = v["quantity"].as_u64().ok_or("quantity is required")? as u32;
    let gift_note = v.get("gift_note").and_then(|n| n.as_str()).map(String::from);
    Ok(NewOrder {
        sku,
        quantity,
        gift_note,
    })
}

fn main() {
    for body in [
        r#"{"sku": "AB-123", "quantity": 2, "gift_note": "Happy birthday"}"#,
        r#"{"sku": "AB-123", "quantity": 4294967297}"#,
        r#"{"sku": "AB-123", "quantity": 2, "giftNote": "Happy birthday"}"#,
        r#"{"sku": "AB-123", "quantity": 2, "gift_note": 42}"#,
        r#"{"sku": "AB-123", "quantity": "2"}"#,
    ] {
        println!("{body}\n  -> {:?}", parse_order(body));
    }
}
