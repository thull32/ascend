pub struct Category {
    pub name: String,
    pub children: Vec<Category>,
}

/// Counts a category and everything under it.
async fn count(category: &Category) -> usize {
    let mut total = 1;
    for child in &category.children {
        total += count(child).await;
    }
    total
}

fn main() {}
