// aux: the allocation counts and timings that compare the port with the rewrite
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(new_size as u64, Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[allow(clippy::all, dead_code)]
mod port {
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
}

#[allow(dead_code)]
mod rewrite {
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
}

const TASKS: u64 = 10_000;
const PEOPLE: u64 = 100;
const TAGS: u64 = 20;

struct Input {
    title: String,
    assignee: String,
    tags: Vec<String>,
}

fn inputs() -> Vec<Input> {
    (0..TASKS)
        .map(|i| Input {
            title: format!("Task number {i} with a realistic title"),
            assignee: format!("user-{}", i % PEOPLE),
            tags: vec![
                format!("tag-{}", i % TAGS),
                format!("tag-{}", (i * 7 + 3) % TAGS),
            ],
        })
        .collect()
}

fn names(prefix: &str, n: u64) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}")).collect()
}

#[derive(Default, Clone, Copy)]
struct Phase {
    ns: f64,
    allocs: u64,
    bytes: u64,
}

fn measure<R>(ops: u64, f: impl FnOnce() -> R) -> (Phase, R) {
    let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
    let t = Instant::now();
    let r = black_box(f());
    let ns = t.elapsed().as_nanos() as f64 / ops as f64;
    let p = Phase {
        ns,
        allocs: (ALLOCS.load(Relaxed) - a0) / ops,
        bytes: (BYTES.load(Relaxed) - b0) / ops,
    };
    (p, r)
}

fn run_port() -> [Phase; 4] {
    let input = inputs();
    let people = names("user", PEOPLE);
    let tags = names("tag", TAGS);
    let (add, mut t) = measure(TASKS, || {
        let mut t = port::Tracker::default();
        for i in input {
            t.add(&i.title, Some(i.assignee), &i.tags);
        }
        t
    });
    let (complete, _) = measure(TASKS / 3, || {
        for id in (1..=TASKS).step_by(3) {
            black_box(t.complete(id));
        }
    });
    let (open, _) = measure(PEOPLE, || {
        for p in &people {
            black_box(t.open_for(p.to_string()));
        }
    });
    let (tagged, _) = measure(TAGS, || {
        for tag in &tags {
            black_box(t.titles_tagged(tag));
        }
    });
    let _ = &mut t;
    [add, complete, open, tagged]
}

fn run_rewrite() -> [Phase; 4] {
    let input = inputs();
    let people = names("user", PEOPLE);
    let tags = names("tag", TAGS);
    let (add, mut t) = measure(TASKS, || {
        let mut t = rewrite::Tracker::default();
        for i in input {
            t.add(i.title, Some(i.assignee), i.tags);
        }
        t
    });
    let (complete, _) = measure(TASKS / 3, || {
        for id in (1..=TASKS).step_by(3) {
            black_box(t.complete(id));
        }
    });
    let (open, _) = measure(PEOPLE, || {
        for p in &people {
            black_box(t.open_for(p));
        }
    });
    let (tagged, _) = measure(TAGS, || {
        for tag in &tags {
            black_box(t.titles_tagged(tag));
        }
    });
    [add, complete, open, tagged]
}

fn main() {
    let labels = ["add", "complete", "open_for", "titles_tagged"];
    let mut best = [[Phase {
        ns: f64::MAX,
        ..Phase::default()
    }; 4]; 2];
    for _round in 0..7 {
        for (k, r) in [run_port(), run_rewrite()].into_iter().enumerate() {
            for j in 0..4 {
                if r[j].ns < best[k][j].ns {
                    best[k][j] = r[j];
                }
            }
        }
    }
    println!("{TASKS} tasks, {PEOPLE} assignees, {TAGS} tags; best of 7 rounds");
    println!(
        "{:<14} {:>12} {:>8} {:>9} | {:>12} {:>8} {:>9}",
        "op", "port ns", "allocs", "bytes", "rewrite ns", "allocs", "bytes"
    );
    for j in 0..4 {
        let (p, r) = (best[0][j], best[1][j]);
        println!(
            "{:<14} {:>12.1} {:>8} {:>9} | {:>12.1} {:>8} {:>9}",
            labels[j], p.ns, p.allocs, p.bytes, r.ns, r.allocs, r.bytes
        );
    }
    println!(
        "size_of Task = {}, RcBox<RefCell<Task>> = {}",
        std::mem::size_of::<rewrite::Task>(),
        std::mem::size_of::<std::cell::RefCell<port::Task>>() + 16
    );
}
