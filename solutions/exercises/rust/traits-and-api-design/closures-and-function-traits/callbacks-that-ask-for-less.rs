/// What a finished job reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub job: String,
    pub succeeded: usize,
    pub failed: usize,
}

/// Calls `op` up to `attempts` times, until it returns `Ok`. Called repeatedly
/// and never shared, so `FnMut` is the weakest bound that works.
pub fn retry<T, E>(attempts: u32, mut op: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let mut last = op();
    for _ in 1..attempts {
        if last.is_ok() {
            break;
        }
        last = op();
    }
    last
}

// Steps run repeatedly and may keep state; the callback runs once. Both are
// `Send` so that a job can move to another task or thread.
type Step = Box<dyn FnMut() -> Result<(), String> + Send>;
type Done = Box<dyn FnOnce(&Report) + Send>;

/// A named list of steps, each retried up to three times, and a callback
/// told the outcome when the job has run.
pub struct Job {
    name: String,
    steps: Vec<Step>,
    on_done: Option<Done>,
}

impl Job {
    pub fn new(name: &str) -> Self {
        Job {
            name: name.to_string(),
            steps: Vec::new(),
            on_done: None,
        }
    }

    #[must_use]
    pub fn step(mut self, step: impl FnMut() -> Result<(), String> + Send + 'static) -> Self {
        self.steps.push(Box::new(step));
        self
    }

    #[must_use]
    pub fn on_done(mut self, callback: impl FnOnce(&Report) + Send + 'static) -> Self {
        self.on_done = Some(Box::new(callback));
        self
    }

    /// Runs every step once, retrying each up to three times.
    pub fn run(mut self) -> Report {
        let mut report = Report {
            job: self.name.clone(),
            succeeded: 0,
            failed: 0,
        };
        for step in &mut self.steps {
            match retry(3, step) {
                Ok(()) => report.succeeded += 1,
                Err(_) => report.failed += 1,
            }
        }
        if let Some(callback) = self.on_done.take() {
            callback(&report);
        }
        report
    }
}
