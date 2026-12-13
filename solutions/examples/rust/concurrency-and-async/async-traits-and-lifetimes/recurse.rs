pub struct Category {
    pub name: String,
    pub children: Vec<Category>,
}

/// Counts a category and everything under it.
async fn count(category: &Category) -> usize {
    let mut total = 1;
    for child in &category.children {
        total += Box::pin(count(child)).await;
    }
    total
}

#[tokio::main]
async fn main() {
    let leaf = |name: &str| Category { name: name.to_string(), children: Vec::new() };
    let books = Category { name: "books".into(), children: vec![leaf("fiction"), leaf("history")] };
    let all = Category { name: "all".into(), children: vec![books, leaf("music")] };
    println!("{} categories", count(&all).await);
}
