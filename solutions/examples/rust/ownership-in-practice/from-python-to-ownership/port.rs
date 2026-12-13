use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub assignee: Option<String>,
    pub tags: Vec<String>,
    pub done: bool,
}

#[derive(Default)]
pub struct Tracker {
    tasks: Vec<Rc<RefCell<Task>>>,
    by_assignee: HashMap<String, Vec<Rc<RefCell<Task>>>>,
    next_id: u64,
}

impl Tracker {
    pub fn add(
        &mut self,
        title: &String,
        assignee: Option<String>,
        tags: &Vec<String>,
    ) -> Rc<RefCell<Task>> {
        self.next_id += 1;
        let task = Rc::new(RefCell::new(Task {
            id: self.next_id,
            title: title.clone(),
            assignee: assignee.clone(),
            tags: tags.clone(),
            done: false,
        }));
        self.tasks.push(task.clone());
        if let Some(name) = assignee {
            self.by_assignee
                .entry(name)
                .or_insert(Vec::new())
                .push(task.clone());
        }
        task
    }

    pub fn find(&self, id: u64) -> Option<Rc<RefCell<Task>>> {
        for task in self.tasks.iter() {
            if task.borrow().id == id {
                return Some(task.clone());
            }
        }
        None
    }

    pub fn complete(&self, id: u64) -> bool {
        match self.find(id) {
            Some(task) => {
                task.borrow_mut().done = true;
                true
            }
            None => false,
        }
    }

    pub fn open_for(&self, assignee: String) -> Vec<Task> {
        let mut result = Vec::new();
        if let Some(tasks) = self.by_assignee.get(&assignee) {
            for task in tasks {
                if !task.borrow().done {
                    result.push(task.borrow().clone());
                }
            }
        }
        result
    }

    pub fn titles_tagged(&self, tag: &String) -> Vec<String> {
        let mut titles = Vec::new();
        for i in 0..self.tasks.len() {
            let task = self.tasks[i].borrow();
            if task.tags.contains(tag) {
                titles.push(task.title.clone());
            }
        }
        titles
    }
}

fn main() {
    let mut tracker = Tracker::default();
    let ops = vec!["ops".to_string(), "security".to_string()];
    tracker.add(
        &"Rotate the TLS certificate".to_string(),
        Some("ana".to_string()),
        &ops,
    );
    tracker.add(
        &"Fix the flaky login test".to_string(),
        Some("bo".to_string()),
        &vec!["ci".to_string()],
    );
    tracker.add(
        &"Write the incident review".to_string(),
        Some("ana".to_string()),
        &vec!["ops".to_string()],
    );
    tracker.complete(1);
    let open: Vec<String> = tracker
        .open_for("ana".to_string())
        .iter()
        .map(|t| t.title.clone())
        .collect();
    println!("{:?}", open);
    println!("{:?}", tracker.titles_tagged(&"ops".to_string()));
}
