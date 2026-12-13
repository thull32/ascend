use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Read once at start-up; never changed afterwards.
pub struct Settings {
    pub site_name: String,
    pub greeting: String,
}

type Handler = Box<dyn Fn(&str) -> String>;

/// A single-threaded router: each route is a closure that owns handles to
/// the state it needs.
pub struct Router {
    routes: HashMap<&'static str, Handler>,
    hits: Rc<Cell<u64>>,
    audit: Rc<RefCell<Vec<String>>>,
}

impl Router {
    pub fn new(settings: Settings) -> Router {
        // Shared and never mutated: `Rc` alone.
        let settings = Rc::new(settings);
        // A `Copy` counter: `Cell`, which cannot panic.
        let hits = Rc::new(Cell::new(0_u64));
        // Mutated in place and not `Copy`: the one place for `RefCell`.
        let audit = Rc::new(RefCell::new(Vec::new()));
        let mut routes: HashMap<&'static str, Handler> = HashMap::new();

        let (s, h) = (Rc::clone(&settings), Rc::clone(&hits));
        routes.insert(
            "/hello",
            Box::new(move |user| {
                h.set(h.get() + 1);
                format!("{}, {user}. Welcome to {}.", s.greeting, s.site_name)
            }),
        );

        let (s, h, a) = (Rc::clone(&settings), Rc::clone(&hits), Rc::clone(&audit));
        routes.insert(
            "/admin",
            Box::new(move |user| {
                h.set(h.get() + 1);
                a.borrow_mut().push(format!("admin opened by {user}"));
                format!("{} admin", s.site_name)
            }),
        );

        let h = Rc::clone(&hits);
        routes.insert("/stats", Box::new(move |_| format!("{} requests", h.get())));

        Router {
            routes,
            hits,
            audit,
        }
    }

    /// The response for `path`, or `None` for an unknown route.
    pub fn handle(&self, path: &str, user: &str) -> Option<String> {
        self.routes.get(path).map(|route| route(user))
    }

    /// Requests served by `/hello` and `/admin`.
    pub fn hits(&self) -> u64 {
        self.hits.get()
    }

    pub fn audit_len(&self) -> usize {
        self.audit.borrow().len()
    }

    pub fn last_audit(&self) -> Option<String> {
        self.audit.borrow().last().cloned()
    }
}
