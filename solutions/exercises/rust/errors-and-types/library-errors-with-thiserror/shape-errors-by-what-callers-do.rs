use std::collections::HashMap;
use std::io;
use std::num::{NonZeroU64, ParseIntError};

/// Rates are units of a currency per US dollar, in millionths.
const ONE_MILLION: NonZeroU64 = NonZeroU64::new(1_000_000).unwrap();

/// Where the daily rates snapshot lives (an object store, in production).
pub trait Store {
    fn latest_snapshot(&self) -> io::Result<String>;
}

/// Why a conversion failed, grouped by what the caller can do about it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RatesError {
    /// The snapshot could not be read. Trying again later may succeed.
    #[error("rates snapshot is unavailable")]
    Unavailable(#[from] io::Error),

    /// The snapshot itself is broken. Retrying cannot help: alert its publisher.
    #[error("rates snapshot is corrupt at line {line}")]
    CorruptSnapshot {
        line: usize,
        #[source]
        source: Option<ParseIntError>,
    },

    /// The caller's amount is not a whole number of cents: fix the request.
    #[error("amount `{amount}` is not a whole number of cents")]
    InvalidAmount {
        amount: String,
        source: ParseIntError,
    },

    /// The snapshot has no rate for this currency: fix the request.
    #[error("unsupported currency `{0}`")]
    UnsupportedCurrency(String),
}

/// Converts `amount`, a whole number of cents as the user typed it, from one
/// currency to another. Each snapshot line is `<CODE> <CODE per USD, in millionths>`.
///
/// # Errors
///
/// See [`RatesError`]: each variant says what the caller can do about it.
pub fn convert(store: &impl Store, amount: &str, from: &str, to: &str) -> Result<u128, RatesError> {
    let cents: u64 = amount
        .trim()
        .parse()
        .map_err(|source| RatesError::InvalidAmount {
            amount: amount.to_string(),
            source,
        })?;
    let rates = parse_snapshot(&store.latest_snapshot()?)?;
    let rate = |code: &str| {
        rates
            .get(code)
            .copied()
            .ok_or_else(|| RatesError::UnsupportedCurrency(code.to_string()))
    };
    let (from_rate, to_rate) = (rate(from)?, rate(to)?);
    Ok(u128::from(cents) * u128::from(to_rate.get()) / u128::from(from_rate.get()))
}

fn parse_snapshot(text: &str) -> Result<HashMap<String, NonZeroU64>, RatesError> {
    let mut rates = HashMap::from([("USD".to_string(), ONE_MILLION)]);
    for (i, line) in text.lines().enumerate() {
        let line_no = i + 1;
        let (code, micros) = line.split_once(' ').ok_or(RatesError::CorruptSnapshot {
            line: line_no,
            source: None,
        })?;
        let micros = micros
            .parse()
            .map_err(|source| RatesError::CorruptSnapshot {
                line: line_no,
                source: Some(source),
            })?;
        rates.insert(code.to_string(), micros);
    }
    Ok(rates)
}
