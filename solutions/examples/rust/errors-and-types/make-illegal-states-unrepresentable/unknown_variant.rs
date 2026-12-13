// aux: what a consumer built before `Returned` existed says when it reads one
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OrderEvent {
    Paid { paid_at: u64 },
    Shipped { tracking: String },
    Cancelled { reason: String },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TolerantEvent {
    Paid {
        paid_at: u64,
    },
    Shipped {
        tracking: String,
    },
    Cancelled {
        reason: String,
    },
    #[serde(other)]
    Unknown,
}

fn main() {
    let new_message = r#"{"state": "returned", "returned_at": 1765600000}"#;
    println!("{:?}", serde_json::from_str::<OrderEvent>(new_message));
    println!("{:?}", serde_json::from_str::<TolerantEvent>(new_message));
}
