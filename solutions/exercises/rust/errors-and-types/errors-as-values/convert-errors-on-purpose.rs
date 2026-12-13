use std::collections::HashMap;
use std::fmt;
use std::num::ParseIntError;
use std::str::FromStr;

/// The order store's error type. It belongs to another module: leave it as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Unavailable,
    UnknownCustomer(u64),
}

/// An in-memory stand-in for the order store.
pub struct Store {
    pub up: bool,
    pub orders: HashMap<u64, Vec<u64>>,
}

impl Store {
    pub fn orders_for(&self, customer: u64) -> Result<Vec<u64>, StoreError> {
        if !self.up {
            return Err(StoreError::Unavailable);
        }
        self.orders
            .get(&customer)
            .cloned()
            .ok_or(StoreError::UnknownCustomer(customer))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RequestError {
    Missing(&'static str),
    BadNumber {
        field: &'static str,
        source: ParseIntError,
    },
    OutOfRange(&'static str),
    Store(StoreError),
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequestError::Missing(field) => write!(f, "missing query parameter `{field}`"),
            RequestError::BadNumber { field, .. } => write!(f, "`{field}` is not a number"),
            RequestError::OutOfRange(field) => write!(f, "`{field}` is out of range"),
            RequestError::Store(_) => write!(f, "the order store failed"),
        }
    }
}

impl std::error::Error for RequestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RequestError::BadNumber { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<StoreError> for RequestError {
    fn from(e: StoreError) -> Self {
        RequestError::Store(e)
    }
}

type Params<'a> = HashMap<&'a str, &'a str>;

/// `None` when the parameter is absent; an error naming it when it is not a number.
fn number<T>(params: &Params, field: &'static str) -> Result<Option<T>, RequestError>
where
    T: FromStr<Err = ParseIntError>,
{
    params
        .get(field)
        .map(|raw| {
            raw.parse()
                .map_err(|source| RequestError::BadNumber { field, source })
        })
        .transpose()
}

/// `GET /orders?customer=42&page=2&per_page=20`: one page of a customer's order ids.
/// Pages count from 1; `page` defaults to 1 and `per_page` to 20.
pub fn page_of_orders(store: &Store, query: &str) -> Result<Vec<u64>, RequestError> {
    let params: Params = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .collect();

    let customer: u64 = number(&params, "customer")?.ok_or(RequestError::Missing("customer"))?;
    let page: usize = number(&params, "page")?.unwrap_or(1);
    let per_page: usize = number(&params, "per_page")?.unwrap_or(20);
    let skip = page
        .checked_sub(1)
        .ok_or(RequestError::OutOfRange("page"))?
        .saturating_mul(per_page);

    let orders = store.orders_for(customer)?;
    Ok(orders.into_iter().skip(skip).take(per_page).collect())
}
