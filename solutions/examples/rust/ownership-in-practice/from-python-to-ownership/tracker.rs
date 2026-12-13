use std::collections::HashMap;

#[derive(Debug)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub assignee: Option<String>,
    pub tags: Vec<String>,
    pub done: bool,
}

#[derive(Default)]
pub struct Tracker {
    tasks: Vec<Task>,
    // Positions in `tasks`, which only grows, so a position never goes stale.
    by_assignee: HashMap<String, Vec<usize>>,
    next_id: u64,
}

impl Tracker {
    pub fn add(&mut self, title: String, assignee: Option<String>, tags: Vec<String>) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        if let Some(name) = &assignee {
            let position = self.tasks.len();
            self.by_assignee
                .entry(name.clone())
                .or_default()
                .push(position);
        }
        self.tasks.push(Task {
            id,
            title,
            assignee,
            tags,
            done: false,
        });
        id
    }

    pub fn find(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn complete(&mut self, id: u64) -> bool {
        match self.tasks.iter_mut().find(|t| t.id == id) {
            Some(task) => {
                task.done = true;
                true
            }
            None => false,
        }
    }

    pub fn open_for(&self, assignee: &str) -> Vec<&Task> {
        let Some(positions) = self.by_assignee.get(assignee) else {
            return Vec::new();
        };
        positions
            .iter()
            .map(|&p| &self.tasks[p])
            .filter(|t| !t.done)
            .collect()
    }

    pub fn titles_tagged(&self, tag: &str) -> Vec<&str> {
        self.tasks
            .iter()
            .filter(|t| t.tags.iter().any(|x| x == tag))
            .map(|t| t.title.as_str())
            .collect()
    }
}

fn main() {
    let mut tracker = Tracker::default();
    let rotate = tracker.add(
        "Rotate the TLS certificate".to_string(),
        Some("ana".to_string()),
        vec!["ops".to_string(), "security".to_string()],
    );
    tracker.add(
        "Fix the flaky login test".to_string(),
        Some("bo".to_string()),
        vec!["ci".to_string()],
    );
    tracker.add(
        "Write the incident review".to_string(),
        Some("ana".to_string()),
        vec!["ops".to_string()],
    );
    tracker.complete(rotate);
    let open: Vec<&str> = tracker
        .open_for("ana")
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    println!("{open:?}");
    println!("{:?}", tracker.titles_tagged("ops"));
}
