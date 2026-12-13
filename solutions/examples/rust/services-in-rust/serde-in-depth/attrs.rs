//! The attributes you will use most, and `flatten` meeting `deny_unknown_fields`.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_page_size() -> u32 {
    50
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListOrders {
    #[serde(default = "default_page_size")]
    pub page_size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(alias = "customer")]
    pub customer_id: u64,
}

#[derive(Debug, Deserialize)]
pub struct Paging {
    pub page_size: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub query: String,
    #[serde(flatten)]
    pub paging: Paging,
}

/// Keeps whatever else the client sent, for forwarding.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tagged {
    pub query: String,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

fn main() {
    for body in [
        r#"{"customerId": 7}"#,
        r#"{"customer": 7, "pageSize": 10, "cursor": "b3JkZXI6OTk="}"#,
        r#"{"customer_id": 7}"#,
    ] {
        match serde_json::from_str::<ListOrders>(body) {
            Ok(q) => println!(
                "{body} -> {q:?}\n  serialised: {}",
                serde_json::to_string(&q).unwrap()
            ),
            Err(e) => println!("{body} -> Err({e})"),
        }
    }
    for body in [
        r#"{"query": "mug", "page_size": 10}"#,
        r#"{"query": "mug", "page_size": 10, "pageSize": 99}"#,
    ] {
        println!(
            "{body} -> {:?}",
            serde_json::from_str::<Search>(body).map_err(|e| e.to_string())
        );
    }
    let body = r#"{"query": "mug", "utm_source": "mail"}"#;
    println!(
        "{body} -> {:?}",
        serde_json::from_str::<Tagged>(body).map_err(|e| e.to_string())
    );
}
