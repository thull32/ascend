//! The four enum representations: what each writes, and what each says about bad input.
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub enum External {
    Shipped { tracking: String },
    Refunded { amount_cents: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Internal {
    Shipped { tracking: String },
    Refunded { amount_cents: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum Adjacent {
    Shipped { tracking: String },
    Refunded { amount_cents: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Untagged {
    Shipped { tracking: String },
    Refunded { amount_cents: u64 },
}

fn try_parse<T: DeserializeOwned + std::fmt::Debug>(label: &str, json: &str) {
    match serde_json::from_str::<T>(json) {
        Ok(v) => println!("  {label:<9} {json}\n            -> {v:?}"),
        Err(e) => println!("  {label:<9} {json}\n            -> error: {e}"),
    }
}

fn main() {
    let tracking = || "1Z999".to_string();
    println!("Serialised:");
    let shipped = External::Shipped {
        tracking: tracking(),
    };
    println!("  external  {}", serde_json::to_string(&shipped).unwrap());
    let shipped = Internal::Shipped {
        tracking: tracking(),
    };
    println!("  internal  {}", serde_json::to_string(&shipped).unwrap());
    let shipped = Adjacent::Shipped {
        tracking: tracking(),
    };
    println!("  adjacent  {}", serde_json::to_string(&shipped).unwrap());
    let shipped = Untagged::Shipped {
        tracking: tracking(),
    };
    println!("  untagged  {}", serde_json::to_string(&shipped).unwrap());

    println!("A refund whose amount is a string:");
    try_parse::<External>("external", r#"{"Refunded": {"amount_cents": "1500"}}"#);
    try_parse::<Internal>(
        "internal",
        r#"{"type": "Refunded", "amount_cents": "1500"}"#,
    );
    try_parse::<Adjacent>(
        "adjacent",
        r#"{"type": "Refunded", "data": {"amount_cents": "1500"}}"#,
    );
    try_parse::<Untagged>("untagged", r#"{"amount_cents": "1500"}"#);

    println!("A variant this version does not know:");
    try_parse::<Internal>("internal", r#"{"type": "Lost", "at": "depot"}"#);
    try_parse::<Untagged>("untagged", r#"{"at": "depot"}"#);

    println!("Untagged picks the first variant that fits:");
    try_parse::<Untagged>("untagged", r#"{"tracking": "1Z999", "amount_cents": 1500}"#);
}
