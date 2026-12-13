use std::collections::HashMap;

/// Counts requests per method and path in an access log whose lines are
/// `METHOD PATH STATUS`, skipping lines that do not have exactly three fields.
/// The busiest endpoint comes first; ties are ordered by method, then path.
pub fn requests_per_endpoint(log: &str) -> Vec<(String, String, u64)> {
    let mut counts: HashMap<(&str, &str), u64> = HashMap::new();
    for line in log.lines() {
        let mut fields = line.split(' ');
        let (Some(method), Some(path), Some(_status), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        *counts.entry((method, path)).or_insert(0) += 1;
    }
    let mut out: Vec<(String, String, u64)> = counts
        .into_iter()
        .map(|((method, path), n)| (method.to_owned(), path.to_owned(), n))
        .collect();
    out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| (&a.0, &a.1).cmp(&(&b.0, &b.1))));
    out
}
