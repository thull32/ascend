// aux: the stale copy that `.clone()` produces when the index owns a second Task
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub done: bool,
}

#[derive(Default)]
pub struct Tracker {
    tasks: Vec<Task>,
    by_assignee: HashMap<String, Vec<Task>>,
}

impl Tracker {
    pub fn add(&mut self, id: u64, title: String, assignee: String) {
        let task = Task {
            id,
            title,
            done: false,
        };
        self.tasks.push(task.clone()); // the compiler's suggestion
        self.by_assignee.entry(assignee).or_default().push(task);
    }

    pub fn complete(&mut self, id: u64) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) {
            task.done = true;
        }
    }

    pub fn open_for(&self, assignee: &str) -> Vec<&str> {
        self.by_assignee
            .get(assignee)
            .into_iter()
            .flatten()
            .filter(|t| !t.done)
            .map(|t| t.title.as_str())
            .collect()
    }
}

fn main() {
    let mut tracker = Tracker::default();
    tracker.add(
        1,
        "Rotate the TLS certificate".to_string(),
        "ana".to_string(),
    );
    tracker.add(
        3,
        "Write the incident review".to_string(),
        "ana".to_string(),
    );
    tracker.complete(1);
    println!("{:?}", tracker.open_for("ana"));
}
