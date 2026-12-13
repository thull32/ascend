use std::num::NonZeroU32;

use serde::Deserialize;

/// A stock-keeping unit: two capital letters, a dash and three digits.
/// Deserialising goes through `TryFrom<String>`, so an invalid one cannot exist.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Sku(String);

impl Sku {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    #[default]
    Standard,
    Express,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOrder {
    pub sku: Sku,
    pub quantity: NonZeroU32,
    /// `"standard"` or `"express"`; standard when left out.
    #[serde(default)]
    pub delivery: Delivery,
    pub gift_note: Option<String>,
}

/// Parses the body of `POST /orders`.
pub fn parse_new_order(body: &str) -> Result<NewOrder, String> {
    serde_json::from_str(body).map_err(|e| e.to_string())
}
