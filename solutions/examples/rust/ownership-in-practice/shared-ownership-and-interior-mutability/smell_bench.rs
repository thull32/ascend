// aux: measures one Arc<Mutex<State>> around everything against narrow locks, eight threads handling requests
use std::collections::{HashMap, VecDeque};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::Instant;

pub struct Config {
    pub site_name: String,
    pub recent_limit: usize,
}

// The habit: one lock around everything the service touches.
pub struct State {
    pub config: Config,
    pub sessions: HashMap<String, String>,
    pub requests: u64,
    pub recent: VecDeque<String>,
}

pub fn handle(state: &Arc<Mutex<State>>, token: &str, path: &str) -> String {
    let mut s = state.lock().unwrap();
    s.requests += 1;
    let user = s.sessions.get(token).cloned().unwrap_or_else(|| "anonymous".to_string());
    s.recent.push_back(format!("{user} {path}"));
    if s.recent.len() > s.config.recent_limit {
        s.recent.pop_front();
    }
    format!("{} served {path} to {user}", s.config.site_name)
}

// The idiom: each field gets the least powerful sharing it needs.
pub struct App {
    config: Config,                            // never changes: no lock
    sessions: RwLock<HashMap<String, String>>, // read on every request, written at login
    requests: AtomicU64,                       // a counter is an atomic
    recent: Mutex<VecDeque<String>>,           // the one thing every request writes
}

impl App {
    pub fn handle(&self, token: &str, path: &str) -> String {
        self.requests.fetch_add(1, Ordering::Relaxed);
        let user = self.sessions.read().unwrap().get(token).cloned();
        let user = user.unwrap_or_else(|| "anonymous".to_string());
        let line = format!("{user} {path}"); // built before the lock is taken
        {
            let mut recent = self.recent.lock().unwrap();
            recent.push_back(line);
            if recent.len() > self.config.recent_limit {
                recent.pop_front();
            }
        }
        format!("{} served {path} to {user}", self.config.site_name)
    }
}

fn sessions() -> HashMap<String, String> {
    (0..1000).map(|i| (format!("tok{i}"), format!("user{i}"))).collect()
}

fn config() -> Config {
    Config {
        site_name: "shop".to_string(),
        recent_limit: 100,
    }
}

fn per_request(threads: usize, n: usize, f: impl Fn(usize) + Sync) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..3 {
        let t = Instant::now();
        thread::scope(|s| {
            for th in 0..threads {
                let f = &f;
                s.spawn(move || {
                    for i in 0..n {
                        f(th * 7 + i);
                    }
                });
            }
        });
        best = best.min(t.elapsed().as_secs_f64() / n as f64 * 1e9);
    }
    best
}

fn main() {
    let n = 200_000;
    let tokens: Vec<String> = (0..1000).map(|i| format!("tok{i}")).collect();
    let state = Arc::new(Mutex::new(State {
        config: config(),
        sessions: sessions(),
        requests: 0,
        recent: VecDeque::new(),
    }));
    let app = Arc::new(App {
        config: config(),
        sessions: RwLock::new(sessions()),
        requests: AtomicU64::new(0),
        recent: Mutex::new(VecDeque::new()),
    });
    for threads in [1, 8] {
        let one_lock = per_request(threads, n, |i| {
            black_box(handle(&state, &tokens[i % 1000], "/orders"));
        });
        let narrow = per_request(threads, n, |i| {
            black_box(app.handle(&tokens[i % 1000], "/orders"));
        });
        // The same narrow version without the per-request write to `recent`.
        let no_shared_write = per_request(threads, n, |i| {
            app.requests.fetch_add(1, Ordering::Relaxed);
            let user = app.sessions.read().unwrap().get(&tokens[i % 1000]).cloned();
            black_box(format!("{} served /orders to {user:?}", app.config.site_name));
        });
        println!(
            "{threads} threads: one lock {one_lock:.0} ns, narrow locks {narrow:.0} ns, \
             no shared write {no_shared_write:.0} ns per request"
        );
    }
}
