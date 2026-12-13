//! One error type per layer, one place that maps to HTTP, one log line per failure.
use std::collections::HashMap;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

/// The domain: no HTTP types anywhere in this module.
mod domain {
    use std::collections::HashMap;
    use std::time::Duration;

    use anyhow::Context;
    use serde::Serialize;

    #[derive(Clone, Serialize)]
    pub struct Order {
        pub id: u64,
        pub shipped: bool,
    }

    #[derive(Debug, thiserror::Error)]
    pub enum OrderError {
        #[error("order {0} not found")]
        NotFound(u64),
        #[error("order {0} has already shipped")]
        AlreadyShipped(u64),
        #[error("the order store is at capacity")]
        Busy { retry_after: Duration },
        #[error("internal error")]
        Internal(#[source] anyhow::Error),
    }

    impl OrderError {
        /// Part of the contract: `Some` means the same request can succeed
        /// later, unchanged; `None` means repeating it will fail the same way.
        pub fn retry_after(&self) -> Option<Duration> {
            match self {
                OrderError::Busy { retry_after } => Some(*retry_after),
                OrderError::NotFound(_)
                | OrderError::AlreadyShipped(_)
                | OrderError::Internal(_) => None,
            }
        }
    }

    impl From<anyhow::Error> for OrderError {
        fn from(e: anyhow::Error) -> Self {
            OrderError::Internal(e)
        }
    }

    pub enum Health {
        Up,
        Busy,
        Broken,
    }

    pub struct Orders {
        pub rows: HashMap<u64, Order>,
        pub health: Health,
    }

    fn connect() -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "connection refused",
        ))
    }

    impl Orders {
        pub fn cancel(&self, id: u64) -> Result<Order, OrderError> {
            match self.health {
                Health::Busy => {
                    return Err(OrderError::Busy {
                        retry_after: Duration::from_secs(2),
                    });
                }
                Health::Broken => {
                    connect()
                        .context("connecting to 10.0.4.7:5432 as orders_rw")
                        .with_context(|| format!("loading order {id}"))?;
                }
                Health::Up => {}
            }
            let order = self.rows.get(&id).ok_or(OrderError::NotFound(id))?;
            if order.shipped {
                return Err(OrderError::AlreadyShipped(id));
            }
            Ok(order.clone())
        }
    }
}

/// The HTTP edge: the only module that knows about status codes.
mod http {
    use std::error::Error;
    use std::sync::Arc;

    use axum::extract::rejection::PathRejection;
    use axum::extract::{Path, Request, State};
    use axum::http::{HeaderValue, StatusCode, header};
    use axum::middleware::Next;
    use axum::response::{IntoResponse, Response};
    use axum::{Json, Router, middleware, routing::post};
    use serde::Serialize;

    use crate::domain::{Order, OrderError, Orders};

    #[derive(Debug)]
    pub enum ApiError {
        Order(OrderError),
        BadPath(PathRejection),
    }

    impl From<OrderError> for ApiError {
        fn from(e: OrderError) -> Self {
            ApiError::Order(e)
        }
    }

    impl From<PathRejection> for ApiError {
        fn from(e: PathRejection) -> Self {
            ApiError::BadPath(e)
        }
    }

    #[derive(Serialize)]
    struct ErrorBody {
        code: &'static str,
        message: String,
    }

    /// What the logging middleware finds in a 5xx response's extensions.
    #[derive(Clone)]
    pub struct Report(pub Arc<OrderError>);

    impl IntoResponse for ApiError {
        fn into_response(self) -> Response {
            let (status, code, message) = match &self {
                ApiError::BadPath(r) => (r.status(), "bad_request", r.body_text()),
                ApiError::Order(e) => match e {
                    OrderError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", e.to_string()),
                    OrderError::AlreadyShipped(_) => {
                        (StatusCode::CONFLICT, "already_shipped", e.to_string())
                    }
                    OrderError::Busy { .. } => {
                        (StatusCode::SERVICE_UNAVAILABLE, "busy", e.to_string())
                    }
                    // A fixed string: the cause goes to the log, never here.
                    OrderError::Internal(_) => (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal",
                        "internal error".to_string(),
                    ),
                },
            };
            let mut res = (status, Json(ErrorBody { code, message })).into_response();
            if let ApiError::Order(e) = self {
                if let Some(wait) = e.retry_after() {
                    let secs = wait.as_secs().max(1);
                    res.headers_mut()
                        .insert(header::RETRY_AFTER, HeaderValue::from(secs));
                }
                if status.is_server_error() {
                    res.extensions_mut().insert(Report(Arc::new(e)));
                }
            }
            res
        }
    }

    /// `Display` of each error in the `source()` chain, outermost first.
    pub fn chain(e: &(dyn Error + 'static)) -> String {
        std::iter::successors(Some(e), |&e| e.source())
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join(": ")
    }

    /// The one place a failed request is logged, with the whole chain.
    async fn log_failures(req: Request, next: Next) -> Response {
        let (method, path) = (req.method().clone(), req.uri().path().to_owned());
        let res = next.run(req).await;
        if let Some(Report(e)) = res.extensions().get::<Report>() {
            tracing::error!(
                %method,
                path,
                status = res.status().as_u16(),
                error.chain = chain(e.as_ref()),
                "request failed"
            );
        }
        res
    }

    async fn cancel(
        State(orders): State<Arc<Orders>>,
        path: Result<Path<u64>, PathRejection>,
    ) -> Result<Json<Order>, ApiError> {
        let Path(id) = path?;
        Ok(Json(orders.cancel(id)?))
    }

    pub fn app(orders: Orders) -> Router {
        Router::new()
            .route("/orders/{id}/cancel", post(cancel))
            .layer(middleware::from_fn(log_failures))
            .with_state(Arc::new(orders))
    }
}

async fn call(app: Router, uri: &str) {
    let req = Request::post(uri).body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let retry = res.headers().get("retry-after").cloned();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let retry = retry.map(|v| format!(" retry-after: {}", v.to_str().unwrap()));
    println!(
        "POST {uri} -> {status}{} {}",
        retry.unwrap_or_default(),
        String::from_utf8_lossy(&body)
    );
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_target(false)
        .with_writer(std::io::stdout)
        .init();
    let rows = || {
        HashMap::from([
            (
                1,
                domain::Order {
                    id: 1,
                    shipped: false,
                },
            ),
            (
                2,
                domain::Order {
                    id: 2,
                    shipped: true,
                },
            ),
        ])
    };
    let with = |health| {
        http::app(domain::Orders {
            rows: rows(),
            health,
        })
    };
    call(with(domain::Health::Up), "/orders/1/cancel").await;
    call(with(domain::Health::Up), "/orders/7/cancel").await;
    call(with(domain::Health::Up), "/orders/2/cancel").await;
    call(with(domain::Health::Up), "/orders/abc/cancel").await;
    call(with(domain::Health::Busy), "/orders/1/cancel").await;
    call(with(domain::Health::Broken), "/orders/1/cancel").await;
}
