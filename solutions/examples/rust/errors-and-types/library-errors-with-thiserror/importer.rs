use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::io;
use std::num::ParseIntError;
use std::path::{Path, PathBuf};

/// Why an import failed, grouped by what the caller can do about it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImportError {
    /// The export could not be read. Usually transient (it has not landed yet,
    /// a mount hiccuped), so trying again later may succeed.
    #[error("could not read export {}", .path.display())]
    ExportUnavailable { path: PathBuf, source: io::Error },

    /// The export is not valid. Retrying cannot help: quarantine the file and
    /// tell whoever produced it.
    #[error("export {} rejected at line {line}", .path.display())]
    ExportRejected {
        path: PathBuf,
        line: usize,
        source: LineError,
    },

    /// The catalogue is the caller's own configuration, and it is broken.
    #[error("could not load catalogue {}", .path.display())]
    BadCatalogue {
        path: PathBuf,
        source: Box<dyn Error + Send + Sync>,
    },
}

/// What is wrong with one line of an export.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LineError {
    #[error("expected `sku,quantity`")]
    Shape,
    #[error("invalid quantity")]
    Quantity(#[source] ParseIntError),
    #[error("unknown sku `{0}`")]
    UnknownSku(String),
}

#[derive(Debug)]
pub struct OrderLine {
    pub sku: String,
    pub quantity: u32,
}

pub fn import(export: &Path, catalogue: &Path) -> Result<Vec<OrderLine>, ImportError> {
    let known = load_catalogue(catalogue).map_err(|source| ImportError::BadCatalogue {
        path: catalogue.to_path_buf(),
        source,
    })?;
    let text = fs::read_to_string(export).map_err(|source| ImportError::ExportUnavailable {
        path: export.to_path_buf(),
        source,
    })?;
    text.lines()
        .enumerate()
        .skip(1)
        .map(|(i, line)| {
            parse_line(line, &known).map_err(|source| ImportError::ExportRejected {
                path: export.to_path_buf(),
                line: i + 1,
                source,
            })
        })
        .collect()
}

fn load_catalogue(path: &Path) -> Result<HashSet<String>, Box<dyn Error + Send + Sync>> {
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

fn parse_line(line: &str, known: &HashSet<String>) -> Result<OrderLine, LineError> {
    let (sku, quantity) = line.split_once(',').ok_or(LineError::Shape)?;
    if !known.contains(sku) {
        return Err(LineError::UnknownSku(sku.to_string()));
    }
    let quantity = quantity.trim().parse().map_err(LineError::Quantity)?;
    Ok(OrderLine {
        sku: sku.to_string(),
        quantity,
    })
}

/// The caller: a nightly job runner.
fn run(export: &Path, catalogue: &Path) {
    match import(export, catalogue) {
        Ok(orders) => println!("imported {} orders", orders.len()),
        Err(e @ ImportError::ExportUnavailable { .. }) => {
            println!("retry in 10 min: {}", report(&e));
        }
        Err(e @ ImportError::ExportRejected { .. }) => {
            println!("quarantined: {}", report(&e));
        }
        Err(e) => println!("paging on-call: {}", report(&e)),
    }
}

/// Every message in the chain, outermost first.
fn report(err: &dyn Error) -> String {
    std::iter::successors(Some(err), |&e| e.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

fn main() {
    let dir = std::env::temp_dir().join("idiom-demo");
    fs::create_dir_all(&dir).unwrap();
    let catalogue = dir.join("catalogue.json");
    fs::write(&catalogue, r#"["A-1", "B-7"]"#).unwrap();
    let export = dir.join("2026-12-01.csv");
    fs::write(&export, "sku,quantity\nA-1, 2\nB-7, two\n").unwrap();
    let broken = dir.join("broken.json");
    fs::write(&broken, r#"["A-1", "B-7""#).unwrap();

    run(&dir.join("2026-12-02.csv"), &catalogue);
    run(&export, &dir.join("catalog.json"));
    run(&export, &broken);
    run(&export, &catalogue);
}
