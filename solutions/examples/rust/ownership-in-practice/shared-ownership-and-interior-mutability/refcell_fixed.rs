use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Default)]
pub struct Cache {
    entries: RefCell<HashMap<String, String>>,
    misses: RefCell<Vec<String>>,
}

impl Cache {
    /// Returns the cached value, computing and storing it on a miss.
    pub fn get_or_load(&self, key: &str, load: impl Fn(&Cache, &str) -> String) -> String {
        if let Some(v) = self.entries.borrow().get(key) {
            return v.clone();
        } // the shared borrow ends here
        self.misses.borrow_mut().push(key.to_string());
        let value = load(self, key); // no borrow of `entries` is alive during the call
        self.entries.borrow_mut().insert(key.to_string(), value.clone());
        value
    }
}

fn main() {
    let cache = Cache::default();
    let user = cache.get_or_load("user:7", |_, _| "ana".to_string());
    println!("{user}");
    let greeting = cache.get_or_load("greeting:7", |c, _| {
        format!("hello, {}", c.get_or_load("user:7", |_, _| unreachable!()))
    });
    println!("{greeting}");
    println!("misses: {:?}", cache.misses.borrow());
}
