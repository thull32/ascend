use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub struct Config {
    pub name: String,
}

pub fn handles(config: &Rc<Config>) -> (Rc<Config>, Rc<Config>) {
    let a = config.clone();
    let b = Rc::clone(config);
    (a, b)
}

pub fn shared_counter() -> Arc<RefCell<u64>> {
    Arc::new(RefCell::new(0))
}

fn main() {}
