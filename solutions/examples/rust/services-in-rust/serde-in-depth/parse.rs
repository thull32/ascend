//! Deserialise into a type that cannot be invalid: `try_from` on a newtype.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sku(String);

impl TryFrom<String> for Sku {
    type Error = String;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        let b = s.as_bytes();
        let ok = b.len() == 6
            && b[..2].iter().all(u8::is_ascii_uppercase)
            && b[2] == b'-'
            && b[3..].iter().all(u8::is_ascii_digit);
        if ok {
            Ok(Sku(s))
        } else {
            Err(format!(
                "invalid sku `{s}`: expected two capital letters, a dash and three digits"
            ))
        }
    }
}

impl From<Sku> for String {
    fn from(sku: Sku) -> String {
        sku.0
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewLine {
    pub sku: Sku,
    pub quantity: std::num::NonZeroU32,
}

fn main() {
    for body in [
        r#"{"sku": "AB-123", "quantity": 2}"#,
        r#"{"sku": "ab-12", "quantity": 2}"#,
        r#"{"sku": "AB-123", "quantity": 0}"#,
    ] {
        match serde_json::from_str::<NewLine>(body) {
            Ok(line) => println!("{body}\n  -> {line:?}"),
            Err(e) => println!("{body}\n  -> error: {e}"),
        }
    }
}
