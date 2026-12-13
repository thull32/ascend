//! Numbers and times at a JSON boundary.
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

/// Serialises a `u64` as a JSON string, and accepts it back as one.
mod id_string {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(id: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(id)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Order {
    #[serde(with = "id_string")]
    pub id: u64,
    pub legacy_id: u64,
    pub total_cents: u64,
    pub placed_at: DateTime<Utc>,
}

fn main() {
    let order = Order {
        id: 9_007_199_254_740_993,
        legacy_id: 9_007_199_254_740_993,
        total_cents: 1999,
        placed_at: Utc.with_ymd_and_hms(2026, 12, 13, 9, 30, 0).unwrap(),
    };
    let json = serde_json::to_string(&order).unwrap();
    println!("{json}");
    let back: Order = serde_json::from_str(&json).unwrap();
    println!("round trip: id {} placed_at {}", back.id, back.placed_at);
    println!("0.1 + 0.2 as f64 = {}", 0.1_f64 + 0.2);
}
