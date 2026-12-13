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

use anyhow::{Context, Result, bail, ensure};
use order_import::{ImportError, import};
use std::fs;
use std::path::{Path, PathBuf};

struct Config {
    exports: PathBuf,
    catalogue: PathBuf,
    max_files: usize,
}

fn load_config(path: &Path) -> Result<Config> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let (mut exports, mut catalogue, mut max_files) = (None, None, 100);
    for (i, line) in text.lines().enumerate() {
        let (key, value) = line
            .split_once('=')
            .with_context(|| format!("line {}: expected `key = value`", i + 1))?;
        let value = value.trim();
        match key.trim() {
            "exports" => exports = Some(PathBuf::from(value)),
            "catalogue" => catalogue = Some(PathBuf::from(value)),
            "max_files" => {
                max_files = value
                    .parse()
                    .with_context(|| format!("line {}: `max_files` must be a number", i + 1))?;
            }
            other => bail!("line {}: unknown key `{other}`", i + 1),
        }
    }
    ensure!(max_files > 0, "`max_files` must be at least 1");
    Ok(Config {
        exports: exports.context("`exports` is not set")?,
        catalogue: catalogue.context("`catalogue` is not set")?,
        max_files,
    })
}

/// Imports every export; returns how many orders were imported and which
/// exports should be retried on the next run.
fn run(config: &Config) -> Result<(usize, Vec<PathBuf>)> {
    let mut entries: Vec<PathBuf> = fs::read_dir(&config.exports)
        .with_context(|| format!("listing {}", config.exports.display()))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()
        .with_context(|| format!("listing {}", config.exports.display()))?;
    entries.sort();
    entries.truncate(config.max_files);

    let (mut imported, mut retry) = (0, Vec::new());
    for path in entries {
        match import(&path, &config.catalogue) {
            Ok(n) => imported += n,
            // The one failure this program handles: decided while the type is known.
            Err(ImportError::ExportUnavailable { .. }) => retry.push(path),
            // The library's message already names the file: no context to add.
            Err(e) => return Err(e.into()),
        }
    }
    Ok((imported, retry))
}

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "runner.conf".into());
    let config = load_config(Path::new(&path)).context("loading configuration")?;
    let (imported, retry) = run(&config).context("running the nightly import")?;
    println!(
        "imported {imported} orders; {} exports to retry",
        retry.len()
    );
    Ok(())
}
