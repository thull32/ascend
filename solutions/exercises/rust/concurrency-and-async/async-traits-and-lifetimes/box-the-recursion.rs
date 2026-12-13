use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: u32,
    pub name: String,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    Missing(u32),
    /// The category sits deeper than `MAX_DEPTH`: the data has a cycle.
    TooDeep(u32),
}

/// The root is at depth 0; no category may sit at depth `MAX_DEPTH` or below.
pub const MAX_DEPTH: usize = 8;

/// Stands in for the categories table: every row lookup takes 10 ms.
pub struct Catalog {
    rows: HashMap<u32, (String, Vec<u32>)>,
}

impl Catalog {
    pub fn new(rows: &[(u32, &str, &[u32])]) -> Self {
        let rows = rows
            .iter()
            .map(|(id, name, children)| (*id, (name.to_string(), children.to_vec())))
            .collect();
        Catalog { rows }
    }

    /// The category's name and the ids of its direct children.
    pub async fn row(&self, id: u32) -> Result<(String, Vec<u32>), LoadError> {
        tokio::time::sleep(Duration::from_millis(10)).await;
        self.rows.get(&id).cloned().ok_or(LoadError::Missing(id))
    }
}

/// Loads a category and everything below it, one row at a time.
pub async fn load_tree(catalog: &Catalog, id: u32) -> Result<Node, LoadError> {
    load_at(catalog, id, 0).await
}

async fn load_at(catalog: &Catalog, id: u32, depth: usize) -> Result<Node, LoadError> {
    if depth >= MAX_DEPTH {
        return Err(LoadError::TooDeep(id));
    }
    let (name, child_ids) = catalog.row(id).await?;
    let mut children = Vec::new();
    for child in child_ids {
        // Boxed: a future that contained itself would have no finite size.
        children.push(Box::pin(load_at(catalog, child, depth + 1)).await?);
    }
    Ok(Node { id, name, children })
}
