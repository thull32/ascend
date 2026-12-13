use std::collections::HashSet;
use std::error::Error;

/// Why a catalogue could not be loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CatalogueError {
    /// The text is not a JSON list of strings. The parser's error is the
    /// source, boxed, so which JSON library we use stays our business.
    #[error("catalogue is not a JSON list of skus (line {line})")]
    Parse {
        line: usize,
        source: Box<dyn Error + Send + Sync>,
    },
    /// The same sku is listed twice.
    #[error("sku `{0}` is listed twice")]
    Duplicate(String),
    /// The list is empty, which is always a mistake upstream.
    #[error("catalogue lists no skus")]
    Empty,
}

/// Parses a catalogue: a JSON list of distinct skus.
///
/// # Errors
///
/// See [`CatalogueError`].
pub fn parse_catalogue(text: &str) -> Result<HashSet<String>, CatalogueError> {
    let skus: Vec<String> = serde_json::from_str(text).map_err(|e| CatalogueError::Parse {
        line: e.line(),
        source: e.into(),
    })?;
    if skus.is_empty() {
        return Err(CatalogueError::Empty);
    }
    let mut set = HashSet::new();
    for sku in skus {
        if set.contains(&sku) {
            return Err(CatalogueError::Duplicate(sku));
        }
        set.insert(sku);
    }
    Ok(set)
}
