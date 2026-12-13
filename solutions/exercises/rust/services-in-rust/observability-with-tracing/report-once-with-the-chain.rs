use std::collections::HashMap;
use std::error::Error;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    U64(u64),
    Str(String),
}

/// Where events go: `tracing` in production, a recording fake in the tests.
/// Leave it as it is.
pub trait Recorder {
    fn event(&self, level: Level, message: &str, fields: &[(&'static str, Value)]);
}

/// The database driver's error. Leave it as it is.
#[derive(Debug)]
pub struct DbError {
    pub detail: String,
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "query failed: {}", self.detail)
    }
}

impl Error for DbError {}

/// An in-memory stand-in for the orders table: id to total in cents. When
/// `failure` is set, every query fails with it. Leave it as it is.
pub struct Db {
    pub orders: HashMap<u64, u64>,
    pub failure: Option<String>,
}

impl Db {
    pub fn total(&self, id: u64) -> Result<Option<u64>, DbError> {
        match &self.failure {
            Some(detail) => Err(DbError {
                detail: detail.clone(),
            }),
            None => Ok(self.orders.get(&id).copied()),
        }
    }
}

#[derive(Debug)]
pub enum OrderError {
    NotFound(u64),
    Store { id: u64, source: DbError },
}

impl fmt::Display for OrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrderError::NotFound(id) => write!(f, "order {id} not found"),
            OrderError::Store { id, .. } => write!(f, "loading order {id}"),
        }
    }
}

impl Error for OrderError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            OrderError::NotFound(_) => None,
            OrderError::Store { source, .. } => Some(source),
        }
    }
}

pub fn load_order(db: &Db, id: u64) -> Result<u64, OrderError> {
    match db.total(id) {
        Ok(Some(total)) => Ok(total),
        Ok(None) => Err(OrderError::NotFound(id)),
        Err(source) => Err(OrderError::Store { id, source }),
    }
}

/// `Display` of each error in the `source()` chain, outermost first.
fn chain(e: &(dyn Error + 'static)) -> String {
    std::iter::successors(Some(e), |&e| e.source())
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join(": ")
}

/// `GET /orders/{id}`: the HTTP status of the response.
pub fn handle(rec: &dyn Recorder, db: &Db, request_id: &str, id: u64) -> u16 {
    match load_order(db, id) {
        Ok(_) => 200,
        Err(OrderError::NotFound(_)) => 404,
        Err(e) => {
            rec.event(
                Level::Error,
                "request failed",
                &[
                    ("request_id", Value::Str(request_id.to_string())),
                    ("error.chain", Value::Str(chain(&e))),
                ],
            );
            500
        }
    }
}
