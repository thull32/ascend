//! Names every blessed crate, so a build of this template compiles each one
//! (and its dependencies) for wasm32-wasip1. Jobs never link this crate.
pub use anyhow;
pub use axum;
pub use bytes;
pub use futures;
pub use http_body_util;
pub use itertools;
pub use serde;
pub use serde_json;
pub use thiserror;
pub use tokio;
pub use tower;
