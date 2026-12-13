//! Passing JSON through without parsing it: `RawValue`.
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// A webhook envelope: the service reads `kind` and `id`, and stores the
/// payload exactly as the sender wrote it (for signatures and replays).
#[derive(Deserialize, Serialize)]
pub struct Envelope<'a> {
    pub kind: &'a str,
    pub id: &'a str,
    #[serde(borrow)]
    pub payload: &'a RawValue,
}

fn main() {
    let body =
        r#"{"kind": "refund", "id": "evt_91", "payload": {"amount": 1500,  "note": "late"}}"#;
    let env: Envelope = serde_json::from_str(body).unwrap();
    println!(
        "{} {} -> stored payload: {}",
        env.kind,
        env.id,
        env.payload.get()
    );
}
