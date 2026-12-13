// aux: discards five standard-library return values to show the unused_must_use warnings quoted in the lesson
pub async fn refresh() {}

pub async fn demo(name: &str, prices: &[u64], path: &std::path::Path) {
    name.to_uppercase();
    prices.iter().map(|p| p * 2);
    std::fs::remove_file(path);
    prices.len().checked_add(1);
    refresh();
}
