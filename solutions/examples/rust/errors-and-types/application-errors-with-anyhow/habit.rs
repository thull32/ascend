//! The nightly job runner: an application on top of the `order_import` library.

mod order_import {
    //! The library from the lesson on thiserror, condensed.
    use std::collections::HashSet;
    use std::error::Error;
    use std::fs;
    use std::io;
    use std::num::ParseIntError;
    use std::path::{Path, PathBuf};

    #[derive(Debug, thiserror::Error)]
    #[non_exhaustive]
    pub enum ImportError {
        #[error("could not read export {}", .path.display())]
        ExportUnavailable { path: PathBuf, source: io::Error },
        #[error("export {} rejected at line {line}", .path.display())]
        ExportRejected {
            path: PathBuf,
            line: usize,
            source: LineError,
        },
        #[error("could not load catalogue {}", .path.display())]
        BadCatalogue {
            path: PathBuf,
            source: Box<dyn Error + Send + Sync>,
        },
    }

    #[derive(Debug, thiserror::Error)]
    #[non_exhaustive]
    pub enum LineError {
        #[error("expected `sku,quantity`")]
        Shape,
        #[error("invalid quantity")]
        Quantity(#[source] ParseIntError),
        #[error("unknown sku `{0}`")]
        UnknownSku(String),
    }

    pub fn import(export: &Path, catalogue: &Path) -> Result<usize, ImportError> {
        let text = fs::read_to_string(catalogue).map_err(|e| ImportError::BadCatalogue {
            path: catalogue.to_path_buf(),
            source: e.into(),
        })?;
        let known: HashSet<String> =
            serde_json::from_str(&text).map_err(|e| ImportError::BadCatalogue {
                path: catalogue.to_path_buf(),
                source: e.into(),
            })?;
        let text = fs::read_to_string(export).map_err(|source| ImportError::ExportUnavailable {
            path: export.to_path_buf(),
            source,
        })?;
        for (i, line) in text.lines().enumerate().skip(1) {
            let rejected = |source| ImportError::ExportRejected {
                path: export.to_path_buf(),
                line: i + 1,
                source,
            };
            let (sku, quantity) = line.split_once(',').ok_or(rejected(LineError::Shape))?;
            if !known.contains(sku) {
                return Err(rejected(LineError::UnknownSku(sku.to_string())));
            }
            let _: u32 = quantity
                .trim()
                .parse()
                .map_err(|e| rejected(LineError::Quantity(e)))?;
        }
        Ok(text.lines().count().saturating_sub(1))
    }
}

use order_import::ImportError;
use std::fs;
use std::num::ParseIntError;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
enum RunnerError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("bad config: {0}")]
    Config(String),
    #[error("import error: {0}")]
    Import(#[from] ImportError),
}

struct Config {
    exports: PathBuf,
    catalogue: PathBuf,
    max_files: usize,
}

fn load_config(path: &Path) -> Result<Config, RunnerError> {
    let text = fs::read_to_string(path)?;
    let (mut exports, mut catalogue, mut max_files) = (None, None, 100);
    for line in text.lines() {
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| RunnerError::Config(format!("Invalid line: {line}")))?;
        let value = value.trim();
        match key.trim() {
            "exports" => exports = Some(PathBuf::from(value)),
            "catalogue" => catalogue = Some(PathBuf::from(value)),
            "max_files" => {
                max_files = value
                    .parse()
                    .map_err(|e: ParseIntError| RunnerError::Config(e.to_string()))?;
            }
            other => return Err(RunnerError::Config(format!("Unknown key {other}"))),
        }
    }
    Ok(Config {
        exports: exports.ok_or_else(|| RunnerError::Config("missing exports".into()))?,
        catalogue: catalogue.ok_or_else(|| RunnerError::Config("missing catalogue".into()))?,
        max_files,
    })
}

fn run(config: &Config) -> Result<usize, RunnerError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(&config.exports)? {
        entries.push(entry?.path());
    }
    entries.sort();
    entries.truncate(config.max_files);
    let mut imported = 0;
    for path in entries {
        imported += order_import::import(&path, &config.catalogue)?;
    }
    Ok(imported)
}

fn main() -> Result<(), RunnerError> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "runner.conf".into());
    let config = load_config(Path::new(&path))?;
    let imported = run(&config)?;
    println!("imported {imported} orders");
    Ok(())
}
