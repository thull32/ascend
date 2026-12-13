// aux: input to `RUSTC_BOOTSTRAP=1 rustc --edition 2024 --crate-type lib -Zunpretty=expanded`, whose output the lesson quotes
use std::sync::Arc;

#[derive(Clone, PartialEq)]
pub struct Handle<T> {
    inner: Arc<T>,
}
