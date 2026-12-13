//! A hand-written `Deserialize`: a timeout given as seconds or as "30s" / "5m".
use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use serde::de::{self, Deserializer, Visitor};

#[derive(Debug, PartialEq)]
pub struct Timeout(pub Duration);

struct TimeoutVisitor;

impl<'de> Visitor<'de> for TimeoutVisitor {
    type Value = Timeout;

    // Completes the sentence "invalid type: ..., expected ...".
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a number of seconds or a string such as \"30s\" or \"5m\"")
    }

    fn visit_u64<E: de::Error>(self, secs: u64) -> Result<Timeout, E> {
        Ok(Timeout(Duration::from_secs(secs)))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Timeout, E> {
        let (digits, unit) = text.split_at(text.len().saturating_sub(1));
        let n: u64 = digits
            .parse()
            .map_err(|_| E::invalid_value(de::Unexpected::Str(text), &self))?;
        match unit {
            "s" => Ok(Timeout(Duration::from_secs(n))),
            "m" => Ok(Timeout(Duration::from_secs(n * 60))),
            _ => Err(E::invalid_value(de::Unexpected::Str(text), &self)),
        }
    }
}

impl<'de> Deserialize<'de> for Timeout {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Timeout, D::Error> {
        d.deserialize_any(TimeoutVisitor)
    }
}

#[derive(Debug, Deserialize)]
pub struct Upstream {
    pub url: String,
    pub timeout: Timeout,
}

fn main() {
    for timeout in ["30", r#""30s""#, r#""5m""#, r#""5h""#, "true"] {
        let json = format!(r#"{{"url": "https://pay.example", "timeout": {timeout}}}"#);
        match serde_json::from_str::<Upstream>(&json) {
            Ok(u) => println!("{timeout:<6} -> {:?}", u.timeout.0),
            Err(e) => println!("{timeout:<6} -> error: {e}"),
        }
    }
}
