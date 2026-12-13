use anyhow::{Context, Result};
use std::io;
use std::num::ParseIntError;

#[derive(Debug, PartialEq, Eq)]
pub struct Rate {
    pub code: String,
    pub micros: u64,
}

/// Why a snapshot could not be parsed. Every failure is at a line.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RatesError {
    #[error("line {line}: expected `<CODE> <rate>`")]
    Shape { line: usize },
    #[error("line {line}: invalid rate")]
    Rate { line: usize, source: ParseIntError },
}

impl RatesError {
    /// The 1-based line the snapshot is corrupt at.
    #[must_use]
    pub fn line(&self) -> usize {
        match self {
            RatesError::Shape { line } | RatesError::Rate { line, .. } => *line,
        }
    }
}

/// Parses a snapshot: one `<CODE> <units per USD, in millionths>` per line.
/// Used by `refresh`, and by the reconciliation job in another crate.
///
/// # Errors
///
/// [`RatesError`] names the first line that is not a valid rate.
pub fn parse_rates(text: &str) -> Result<Vec<Rate>, RatesError> {
    let mut rates = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line_no = i + 1;
        let (code, micros) = line
            .split_once(' ')
            .ok_or(RatesError::Shape { line: line_no })?;
        let micros = micros.parse().map_err(|source| RatesError::Rate {
            line: line_no,
            source,
        })?;
        rates.push(Rate {
            code: code.to_string(),
            micros,
        });
    }
    Ok(rates)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The snapshot was valid and this many rates were published.
    Published(usize),
    /// The snapshot is corrupt at this line: tell the provider, keep yesterday's rates.
    Rejected { line: usize },
}

/// Fetches the day's snapshot and publishes it, or rejects it if it is corrupt.
/// A failure to fetch is an error for the scheduler to report.
///
/// # Errors
///
/// Fails when the snapshot cannot be fetched.
pub fn refresh(fetch: impl FnOnce() -> io::Result<String>) -> Result<Outcome> {
    let text = fetch().context("fetching the rates snapshot")?;
    match parse_rates(&text) {
        Ok(rates) => Ok(Outcome::Published(rates.len())),
        Err(e) => Ok(Outcome::Rejected { line: e.line() }),
    }
}
