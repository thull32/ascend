use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub enum ReportError {
    /// The 1-based number of a line that is not `sku,quantity`.
    BadLine(usize),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub skus: usize,
    pub total_units: u64,
    pub rows: Vec<String>,
}

/// Builds the stock report from `sku,quantity` lines. Blank lines are ignored
/// and repeated SKUs are added up; rows come out sorted by SKU.
///
/// # Errors
///
/// Returns [`ReportError::BadLine`] with the line's 1-based number when a
/// non-blank line has no comma or its quantity is not a whole number.
pub fn report(input: &str) -> Result<Report, ReportError> {
    let mut stock: BTreeMap<String, u64> = BTreeMap::new();
    for (i, line) in input.lines().map(str::trim).enumerate() {
        if line.is_empty() {
            continue;
        }
        let Some((sku, quantity)) = line.split_once(',') else {
            return Err(ReportError::BadLine(i + 1));
        };
        let quantity: u64 = quantity
            .trim()
            .parse()
            .map_err(|_| ReportError::BadLine(i + 1))?;
        *stock.entry(sku.trim().to_string()).or_insert(0) += quantity;
    }
    let rows = stock
        .iter()
        .map(|(sku, quantity)| format_row(sku, *quantity))
        .collect();
    Ok(Report {
        skus: stock.len(),
        total_units: stock.values().sum(),
        rows,
    })
}

fn format_row(sku: &str, quantity: u64) -> String {
    format!("{sku}: {quantity}")
}
