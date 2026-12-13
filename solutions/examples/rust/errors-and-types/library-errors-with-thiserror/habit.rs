use std::collections::HashSet;
use std::error::Error as _;
use std::fs;
use std::num::ParseIntError;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("parse error: {0}")]
    Parse(#[from] ParseIntError),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug)]
pub struct OrderLine {
    pub sku: String,
    pub quantity: u32,
}

pub fn import(export: &Path, catalogue: &Path) -> Result<Vec<OrderLine>, Error> {
    let known: HashSet<String> = serde_json::from_str(&fs::read_to_string(catalogue)?)?;
    let text = fs::read_to_string(export)?;
    let mut orders = Vec::new();
    for line in text.lines().skip(1) {
        let Some((sku, quantity)) = line.split_once(',') else {
            return Err(Error::Other(format!("bad line: {line}")));
        };
        if !known.contains(sku) {
            return Err(Error::Other(format!("unknown sku {sku}")));
        }
        let quantity = quantity.trim().parse()?;
        orders.push(OrderLine {
            sku: sku.to_string(),
            quantity,
        });
    }
    Ok(orders)
}

fn main() {
    let dir = std::env::temp_dir().join("habit-demo");
    fs::create_dir_all(&dir).unwrap();
    let catalogue = dir.join("catalogue.json");
    fs::write(&catalogue, r#"["A-1", "B-7"]"#).unwrap();
    let export = dir.join("2026-12-01.csv");
    fs::write(&export, "sku,quantity\nA-1, 2\nB-7, two\n").unwrap();

    for (export, catalogue) in [
        (dir.join("2026-12-02.csv"), catalogue.clone()), // not landed yet
        (export.clone(), dir.join("catalog.json")),      // typo in our config
        (export.clone(), catalogue.clone()),             // bad line
    ] {
        let err = import(&export, &catalogue).unwrap_err();
        // What a logger that walks the chain prints:
        let mut line = err.to_string();
        let mut source = err.source();
        while let Some(s) = source {
            line = format!("{line}: {s}");
            source = s.source();
        }
        println!("{line}");
    }
}
