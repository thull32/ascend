//! Zero-copy deserialisation: `&str` borrows or fails; `Cow` borrows when it can.
use std::borrow::Cow;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct LineRef<'a> {
    pub sku: &'a str,
    pub name: &'a str,
}

#[derive(Debug, Deserialize)]
pub struct LineCow<'a> {
    #[serde(borrow)]
    pub sku: Cow<'a, str>,
    #[serde(borrow)]
    pub name: Cow<'a, str>,
}

fn kind(s: &Cow<'_, str>) -> &'static str {
    match s {
        Cow::Borrowed(_) => "borrowed",
        Cow::Owned(_) => "owned",
    }
}

fn main() {
    let plain = r#"{"sku": "AB-123", "name": "Blue mug"}"#;
    let escaped = r#"{"sku": "AB-123", "name": "Blue \"Classic\" mug"}"#;
    for json in [plain, escaped] {
        match serde_json::from_str::<LineRef>(json) {
            Ok(line) => println!("&str: {line:?}"),
            Err(e) => println!("&str: error: {e}"),
        }
        let line: LineCow = serde_json::from_str(json).unwrap();
        println!(
            "Cow:  sku {}, name {} ({})",
            kind(&line.sku),
            kind(&line.name),
            line.name
        );
    }
}
