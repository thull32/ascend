---
slug: axum-and-tower
title: "axum and tower: handlers are functions, middleware is a service"
description: Write axum handlers whose argument types do the parsing and the authorisation, pass state explicitly, wrap cross-cutting work in tower layers in an order you can predict, and read this app's router and middleware stack the way a reviewer does, with the cost of each layer measured.
minutes: 60
difficulty: medium
tags: [rust, axum, tower, http, middleware, services, languages]
---
A FastAPI service puts the framework in charge. Decorators register routes, `Depends` injects the database session and the current user, pydantic validates the body, and middleware is a decorator on the app:

```python
db = Database(os.environ["DATABASE_URL"])  # module global


@app.middleware("http")
async def timing(request, call_next):
    started = time.perf_counter()
    response = await call_next(request)
    log.info("%s took %.1f ms", request.url.path, (time.perf_counter() - started) * 1000)
    return response


@app.post("/orders/{order_id}/notes", status_code=201)
async def add_note(order_id: int, note: NewNote, user: User = Depends(current_user)):
    await db.add_note(order_id, user.name, note.text)
```

The first port to axum keeps the shape the Python engineer knows how to type without a framework doing it: a global for the store, the token check at the top of each handler, the timing inline. It compiles, and every endpoint does what it says (the whole file is in `solutions/examples`):

```rust
static NOTES: LazyLock<Mutex<HashMap<u64, Vec<String>>>> = LazyLock::new(Default::default);

#[derive(Deserialize)]
struct NewNote {
    text: String,
}

#[derive(Serialize)]
struct Notes {
    order_id: u64,
    notes: Vec<String>,
}

fn user_from(headers: &HeaderMap) -> Option<String> {
    let value = headers.get("authorization")?.to_str().ok()?;
    let token = value.strip_prefix("Bearer ")?;
    (token == "alice-token").then(|| "alice".to_string())
}

async fn list_notes(
    headers: HeaderMap,
    Path(order_id): Path<u64>,
) -> Result<Json<Notes>, StatusCode> {
    let started = Instant::now();
    if user_from(&headers).is_none() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let notes = NOTES.lock().unwrap().get(&order_id).cloned();
    println!("list_notes took {:?}", started.elapsed());
    let notes = notes.unwrap_or_default();
    Ok(Json(Notes { order_id, notes }))
}
```

`add_note` repeats the same two opening moves; `clear_notes` was written later, by someone else:

```rust
async fn clear_notes(Path(order_id): Path<u64>) -> StatusCode {
    NOTES.lock().unwrap().remove(&order_id);
    StatusCode::NO_CONTENT
}
```

Four requests, sent through the router in-process with `tower::ServiceExt::oneshot` (no socket):

```text
add_note took 4.84µs
POST /orders/7/notes as alice -> 201 Created
GET /orders/7/notes as anonymous -> 401 Unauthorized
DELETE /orders/7/notes as anonymous -> 204 No Content
list_notes took 2.22µs
GET /orders/7/notes as alice -> 200 OK {"order_id":7,"notes":[]}
```

An anonymous caller deleted Alice's note. The review says why, in four comments:

1. **Authentication is an `if` in each handler, so forgetting it is silent.** `clear_notes` has no check, nothing failed to compile, and the bug is visible only to someone who reads every handler. In FastAPI the same mistake is a missing `Depends`; the fix in axum is to make the user an argument type, so a handler that needs one cannot be written without it.
2. **The store is a global.** Every router in the process shares `NOTES`, so two tests that each build `app()` see each other's data (cargo runs tests on parallel threads in one process), and the handler's signature hides its biggest dependency. axum passes state in explicitly, and the compiler checks it is there.
3. **Timing lives in the handlers, and only on the happy path.** The two 401s were never timed or logged, and the delete never at all. Work that applies to every request is middleware.
4. **`StatusCode` as the error type.** Fine for a sketch; a service maps one error type to responses in one place. That is the subject of [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary), and this lesson does not repeat it.

## The idiom: state passed in, identity as a type, timing as a layer

```rust
#[derive(Clone, Default)]
pub struct AppState {
    notes: Arc<Mutex<HashMap<u64, Vec<String>>>>,
}

/// A handler that takes this argument cannot run for an anonymous request.
pub struct CurrentUser(String);

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        match token {
            Some("alice-token") => Ok(CurrentUser("alice".into())),
            _ => Err(StatusCode::UNAUTHORIZED),
        }
    }
}

async fn timing(req: Request, next: Next) -> Response {
    let (method, path) = (req.method().clone(), req.uri().path().to_owned());
    let started = Instant::now();
    let res = next.run(req).await;
    let status = res.status().as_u16();
    println!("{method} {path} -> {status} in {:?}", started.elapsed());
    res
}
```

```rust
async fn clear_notes(
    State(state): State<AppState>,
    _user: CurrentUser,
    Path(order_id): Path<u64>,
) -> StatusCode {
    state.notes.lock().unwrap().remove(&order_id);
    StatusCode::NO_CONTENT
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route(
            "/orders/{id}/notes",
            get(list_notes).post(add_note).delete(clear_notes),
        )
        .layer(middleware::from_fn(timing))
        .with_state(state)
}
```

```text
POST /orders/7/notes -> 201 in 44.861µs
GET /orders/7/notes -> 401 in 5.67µs
DELETE /orders/7/notes -> 401 in 5.45µs
GET /orders/7/notes -> 200 in 17.46µs
  body: {"order_id":7,"notes":["alice: gift wrap"]}
```

Every request is timed, including the ones rejected before a handler ran, and the anonymous delete is a 401. Nothing in `clear_notes` checks anything: the `_user: CurrentUser` argument is the check, and its absence would be visible in the signature, which is where a reviewer looks. The `std::sync::Mutex` is right here because no guard lives across an `.await`; [shared state in async](/learn/rust/concurrency-and-async/shared-state-in-async) covers when it is not.

## A handler is any function the framework can call

axum has no handler base class and no decorator registry. A handler is an ordinary `async fn`, and `get(clear_notes)` compiles only if the function implements axum's `Handler` trait. axum implements it, through a macro, for every async function that meets three conditions (the `handler` module's documentation lists them under "Debugging handler type errors"):

- every argument except the last implements `FromRequestParts`: it can be built from the method, URI, headers and extensions without touching the body;
- the last argument implements `FromRequest`, which may consume the body (anything that implements `FromRequestParts` qualifies too);
- the return type implements `IntoResponse`, and the future is `Send`.

There are blanket implementations for zero to sixteen arguments. [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) traced how one of those trait impls turns a type into behaviour; what matters here is what the rules force on you. The body is a stream that can be read once, so the type system allows exactly one body extractor and puts it last. Extractors run left to right, which makes argument order a policy decision: in this app's `set_lesson` handler the order is `State`, `CurrentUser`, `Path`, `AppJson`, so an anonymous request with a malformed body gets a 401 before a byte of the body is parsed.

Get the order wrong and the compiler complains, unhelpfully:

```rust fails
use axum::extract::Path;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

#[derive(Deserialize)]
struct NewNote {
    text: String,
}

async fn add_note(Json(note): Json<NewNote>, Path(order_id): Path<u64>) -> String {
    format!("{order_id}: {}", note.text)
}

pub fn app() -> Router {
    Router::new().route("/orders/{id}/notes", post(add_note))
}
```

```text
error[E0277]: the trait bound `fn(Json<NewNote>, Path<u64>) -> ... {add_note}: Handler<_, _>` is not satisfied
   --> examples/order.rs:16:52
    |
 16 |     Router::new().route("/orders/{id}/notes", post(add_note))
    |                                               ---- ^^^^^^^^ unsatisfied trait bound
    |                                               |
    |                                               required by a bound introduced by this call
    |
    = help: the trait `Handler<_, _>` is not implemented for fn item `fn(Json<NewNote>, axum::extract::Path<u64>) -> impl Future<Output = String> {add_note}`
    = note: Consider using `#[axum::debug_handler]` to improve the error message
note: required by a bound in `post`
(the location inside axum's source and two notes about long type names are cut)
```

The error points at the route, not the handler, and says only that some bound failed. The note is axum's own (a `#[diagnostic::on_unimplemented]` message), and its advice is good. With axum's `macros` feature, `#[axum::debug_handler]` on the function checks each condition separately and reports the first one that fails, at the argument:

```rust fails
use axum::extract::Path;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

#[derive(Deserialize)]
struct NewNote {
    text: String,
}

#[axum::debug_handler]
async fn add_note(Json(note): Json<NewNote>, Path(order_id): Path<u64>) -> String {
    format!("{order_id}: {}", note.text)
}

pub fn app() -> Router {
    Router::new().route("/orders/{id}/notes", post(add_note))
}
```

```text
error: `Json<_>` consumes the request body and thus must be the last argument to the handler function
  --> examples/order_debug.rs:12:31
   |
12 | async fn add_note(Json(note): Json<NewNote>, Path(order_id): Path<u64>) -> String {
   |                               ^^^^
(the same E0277 as above follows)
```

It also explains the other common failure, a future that is not `Send` because a `MutexGuard` or an `Rc` lives across an `.await`. Add it while a handler does not compile; remove it once it does.

## The extractors you use daily

| Extractor | Reads | Rejection when it fails | Notes |
|---|---|---|---|
| `Path<T>` | Captured path segments, deserialised with serde | 400 (`Invalid URL: Cannot parse ...`) | A tuple for several captures; since 0.8 the tuple's length must match the number of captures exactly |
| `Query<T>` | The query string, via `serde_urlencoded` | 400 | Absent parameters need `Option<T>` or `#[serde(default)]` in `T` |
| `Json<T>` | The body, if `Content-Type` is JSON | 415, 400 or 422 | Body extractor: last. `T: DeserializeOwned` |
| `Form<T>` | A urlencoded body (or the query string on `GET`) | 415, 400 or 422 | Body extractor: last |
| `State<S>` | The router's state | none: checked at compile time | Clones the state per extraction (below) |
| `Extension<T>` | A value some layer inserted into the request | 500 at run time | Typed map keyed by `T`; see the warning below |
| `HeaderMap`, `Method`, `Uri` | The request's own parts | none | Infallible |
| `Option<T>`, `Result<T, T::Rejection>` | Whatever `T` reads | none: you decide | `Result` lets one handler shape a rejection; a wrapper extractor does it for all |

`Json<T>` both extracts and responds; how it deserialises is [serde in depth](/learn/rust/services-in-rust/serde-in-depth)'s territory. Every rejection becomes the response before your handler runs, in axum's plain-text format unless you wrap the extractor, as [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) shows.

## Writing your own extractor

The idiom's `CurrentUser` is ten lines, and it is the pattern for anything a handler needs to know about the request before it starts: who is calling, which tenant, which API version. This app's version, `crates/api/src/extractors.rs`, adds one thing the toy does not have, a cache:

```rust repo:crates/api/src/extractors.rs
/// Sessions are resolved once per request and cached in extensions, so a
/// handler using both extractors still costs one lookup.
async fn resolve(parts: &mut Parts, state: &AppState) -> Result<Option<User>, ApiError> {
    if let Some(cached) = parts.extensions.get::<MaybeUser>() {
        return Ok(cached.0.clone());
    }
    let jar = CookieJar::from_headers(&parts.headers);
    let user = match jar.get(SESSION_COOKIE) {
        Some(cookie) => state.auth.authenticate(cookie.value()).await?,
        None => None,
    };
    parts.extensions.insert(MaybeUser(user.clone()));
    Ok(user)
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        match resolve(parts, state).await? {
            Some(u) => Ok(CurrentUser(u)),
            None => Err(ApiError(ascend_core::AppError::Unauthorized)),
        }
    }
}
```

Three decisions are visible in it.

- **It implements `FromRequestParts`, not `FromRequest`.** It reads only a cookie, so it can sit anywhere before the body extractor. An extractor that does not need the body should never take it.
- **It implements the trait for `AppState` specifically,** not for every `S`, because it needs the auth service. The toy is generic over `S: Send + Sync` because it needs nothing; the cost of the concrete version is that it works only in routers whose state is `AppState`. A library extractor would use `S` with a bound `AuthService: FromRef<S>` (next section).
- **Extensions are a per-request cache.** `parts.extensions` is a map keyed by type (`get::<MaybeUser>()`), created for each request and dropped with it. A handler that takes both `MaybeUser` and `CurrentUser`, or an extractor that runs after a middleware that already resolved the session, costs one database lookup instead of two. The key is the type, so cache under a private newtype; a bare `String` in extensions collides with every other crate that had the same idea.

`async fn` in a trait impl is native Rust since 1.75 (the [async traits](/learn/rust/concurrency-and-async/async-traits-and-lifetimes) lesson covers the rules). axum-core 0.5, released with axum 0.8, replaced `#[async_trait]` on these traits with it, which is why older examples carry the attribute.

The other extractor in that file wraps `Json` so that its rejections speak the API's error format, and it is three lines because axum can derive it:

```rust repo:crates/api/src/extractors.rs
#[derive(Debug, Clone, Copy, Default, axum::extract::FromRequest)]
#[from_request(via(axum::Json), rejection(JsonError))]
pub struct AppJson<T>(pub T);
```

## State: one value, cloned for each request

`Router::with_state(state)` hands the router a value, and `State<S>` gives a handler a copy. The copy is a `Clone`, taken each time the extractor runs, which is why application state is a struct of handles: `Arc`s and pool handles whose clone is a reference-count increment. This app's `AppState` says so in its first line of documentation, and its fields are what you would expect:

```rust repo:crates/api/src/state.rs
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: DatabaseConnection,
    pub curriculum: Arc<Curriculum>,
    pub auth: AuthService,
```

(Twenty-five fields in all: one per service, each service itself holding a `DatabaseConnection` and an `Arc`.)

The type parameter on `Router<S>` is the state the router still *needs*. `Router::new().route("/region", get(region))` where `region` takes `State<AppState>` has type `Router<AppState>`; `.with_state(state)` turns it into `Router<()>`, and only `Router<()>` can be served. Forget `with_state` and the program does not compile:

```rust fails
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::routing::get;

#[derive(Clone)]
struct AppState {
    region: Arc<str>,
}

async fn region(State(state): State<AppState>) -> String {
    state.region.to_string()
}

#[tokio::main]
async fn main() {
    let app = Router::new().route("/region", get(region));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
```

```text
error[E0277]: the trait bound `for<'a> Router<AppState>: tower_service::Service<IncomingStream<'a, tokio::net::TcpListener>>` is not satisfied
   --> examples/nostate.rs:20:27
    |
 20 |     axum::serve(listener, app).await.unwrap();
    |     -----------           ^^^ the trait `for<'a> tower_service::Service<IncomingStream<'a, tokio::net::TcpListener>>` is not implemented for `Router<AppState>`
    |     |
    |     required by a bound introduced by this call
    |
help: `Router` implements trait `tower_service::Service<Request>`
(the two impls for `Router<()>` it lists, and a second error about awaiting, are cut)
```

That is the reason to prefer `State` over `Extension` for anything the application constructs at start-up. `Extension<T>` reads a value a layer put into the request, and nothing checks at compile time that the layer exists. Leave it out and every request to the route fails, at run time:

```rust
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use axum::{Extension, Router};
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Config {
    region: String,
}

async fn region(Extension(config): Extension<Arc<Config>>) -> String {
    config.region.clone()
}

#[tokio::main]
async fn main() {
    // The layer that would insert the extension was never added.
    let app = Router::new().route("/region", get(region));
    let req = Request::get("/region").body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    println!("{status} {}", String::from_utf8_lossy(&body));
    let _ = Config { region: "eu-west-1".into() }.region;
}
```

```text
500 Internal Server Error Missing request extension: Extension of type `alloc::sync::Arc<ext::Config>` was not found. Perhaps you forgot to add it? See `axum::Extension`.
```

`Extension` remains the right tool for what middleware learns *per request* (the matched route, a resolved tenant, a request id), because that does not exist when the router is built. Configuration and services are state.

A handler should ask for the part of the state it uses. `FromRef` (derivable with the `macros` feature) lets `State<Arc<Config>>` extract one field of `AppState`:

```rust
#[derive(Clone, FromRef)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: Db,
}

async fn region(State(config): State<Arc<Config>>) -> String {
    config.region.clone()
}
```

That keeps a handler's dependencies in its signature and lets a sub-router or a library extractor be written against the piece it needs (`S: Send + Sync, Arc<Config>: FromRef<S>`) instead of against the whole application.

### What "cheap to clone" costs

A struct of 24 `Arc`s, the shape of this app's state, against one `Arc` around the same struct, cloned and dropped a million times, best of five, `rustc 1.98.1 -O` on a 32-thread Ryzen 9 9950X3D under WSL2:

| Threads cloning at once | 24 `Arc` fields | One `Arc<Inner>` |
|---|---|---|
| 1 | 180–193 ns | 7–8 ns |
| 8 | 1.3–2.5 µs | 91–107 ns |

One thread pays 24 atomic increments and decrements, about 8 ns a field. Eight threads also pay for the cache lines holding those counters bouncing between cores. Against a handler that makes one database round trip (about a millisecond in the same region) it is noise, which is why the wide struct is a defensible choice for this app. On a hot path serving cached responses at tens of thousands of requests a second per core, it is not: wrap the state as `Arc<AppStateInner>` (or `#[derive(Clone)] struct AppState(Arc<Inner>)`) so a clone is one increment.

## Routing: `route`, `nest`, `merge`, fallbacks

A `Router` maps paths to method routers: `get(list).post(add).delete(clear)` is one `MethodRouter` that answers `405 Method Not Allowed`, with an `Allow` header, for any other method. `nest("/auth", r)` mounts a router under a prefix (inside it, the nested router's handlers see the path with the prefix stripped, and `OriginalUri` still has the full one); `merge(r)` combines two routers at the same level. Registering the same path and method twice panics when the router is built, as do two routers that `merge` with an overlap, which is the right time to find out. `fallback(h)` answers requests no route matched, and `method_not_allowed_fallback(h)` answers the 405 case.

Path syntax changed in axum 0.8.0 (January 2025). The CHANGELOG entry: matchit 0.8 changed captures from `/:single` and `/*many` to `/{single}` and `/{*many}`, and "the old syntax produces a panic to avoid silent change in behavior". A route copied from a 0.7 example does not fail to compile; it panics at start-up:

```rust
use axum::Router;
use axum::extract::Path;
use axum::routing::get;

async fn order(Path(id): Path<u64>) -> String {
    format!("order {id}")
}

fn main() {
    let _app: Router = Router::new().route("/orders/:id", get(order));
    println!("built");
}
```

```text
thread 'main' (2759830) panicked at examples/colon.rs:10:38:
Path segments must not start with `:`. For capture groups, use `{capture}`. If you meant to literally match a segment starting with a colon, call `without_v07_checks` on the router.
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

This app organises routes the way most axum services do: one module per area under `crates/api/src/routes/`, each exposing `fn router() -> Router<AppState>`, and one function in `app.rs` that merges them under `/api`. The progress module is representative:

```rust repo:crates/api/src/routes/progress.rs
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/progress", get(summary))
        .route("/progress/lessons/{track}/{module}/{lesson}", put(set_lesson))
        .route("/progress/modules/{track}/{module}", put(set_module))
        .route("/quizzes/{track}/{module}/{lesson}/grade", post(grade))
        .route("/quizzes/{track}/{module}/{lesson}/generated", post(record_generated))
}

async fn summary(State(state): State<AppState>, CurrentUser(user): CurrentUser) -> ApiResult<Json<ProgressSummary>> {
    Ok(Json(state.progress.summary(user.id).await?))
}
```

A module returns `Router<AppState>` and never calls `with_state`; `app.rs` provides the state once, at the top. And the handler is one line: extract, call one service method, wrap the result. The repository's `CLAUDE.md` makes that a rule:

```text repo:CLAUDE.md
- `crates/core` must not depend on HTTP types. Routes stay thin; logic lives in services.
```

The rule has a mechanical reason in Rust that it lacks in Python. The services live in `crates/core`, whose `Cargo.toml` has no axum, so business logic *cannot* take a `HeaderMap` or return a `StatusCode`, and a job worker or a CLI can call the same `ProgressService` with no HTTP in sight. [Anatomy of a request](/learn/case-study-ascend/the-system/anatomy-of-a-request) follows one request through this split end to end.

## Responses are values

Anything that implements `IntoResponse` can be returned: `&'static str` and `String` (text/plain), `Json<T>` (application/json), `StatusCode`, `Html`, `Redirect`, `()` (an empty 200). Tuples compose them. The axum `response` module documents the shape: an optional `StatusCode` first, then any number of header parts (`[(HeaderName, value); N]`, a `HeaderMap`, a cookie jar), then the body last, each element adding to the response the one before it built. Your own types join in with one `impl`:

```rust
// Status, then headers, then the body: each element adds to the response.
async fn create() -> (
    StatusCode,
    [(header::HeaderName, &'static str); 1],
    Json<Order>,
) {
    let order = Order {
        id: 7,
        total_cents: 2500,
    };
    (
        StatusCode::CREATED,
        [(header::LOCATION, "/orders/7")],
        Json(order),
    )
}

/// A CSV export: a type of your own that knows how to become a response.
struct Csv(Vec<Order>);

impl IntoResponse for Csv {
    fn into_response(self) -> Response {
        let mut body = String::from("id,total_cents\n");
        for o in &self.0 {
            body.push_str(&format!("{},{}\n", o.id, o.total_cents));
        }
        ([(header::CONTENT_TYPE, "text/csv")], body).into_response()
    }
}
```

```text
POST /orders -> 201 Created [content-length: 27, content-type: application/json, location: /orders/7]
GET /customers/3/orders.csv -> 200 OK [content-length: 24, content-type: text/csv]
```

`Result<T, E>` is a response when both sides are, and that is where errors go. Every service in axum has `Infallible` as its error type, so an error is a value that knows its own status and body, mapped from your domain error in exactly one `IntoResponse` impl; this app's is `ApiError` in `crates/api/src/error.rs`, and [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) builds and reviews it in full.

## Middleware is tower

axum has no middleware system of its own. Its `middleware` module documentation opens by saying so: it integrates with tower, so everything in tower and tower-http works with axum. Two traits are the whole model. These are their definitions, with the documentation removed:

```rust
use std::future::Future;
use std::task::{Context, Poll};

/// tower-service 0.3.3
pub trait Service<Request> {
    type Response;
    type Error;
    type Future: Future<Output = Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>>;
    fn call(&mut self, req: Request) -> Self::Future;
}

/// tower-layer 0.3
pub trait Layer<S> {
    type Service;

    fn layer(&self, inner: S) -> Self::Service;
}
```

A `Service` is an asynchronous function from a request to a response, with one addition: `poll_ready`, which lets it say "not now" before it is handed a request. That is backpressure: a concurrency limiter or a connection pool answers `Pending` until it has room, and the caller waits instead of queueing work it cannot do (the documentation of `Service` permits a service to panic if `call` is invoked without a ready `poll_ready`). A `Layer` takes a service and returns a service that wraps it. Your router is a `Service<Request>`; each `.layer(...)` wraps it in another.

You will rarely write a `Service` by hand. axum's `middleware` documentation, under "Routing to services/middleware and backpressure", says axum expects the services in your app not to care about backpressure, always reports itself ready, and drives readiness inside `call`. So a backpressure-sensitive layer (a `ConcurrencyLimit` that should make callers wait) belongs around the whole app, outside the router, and inside the router a layer that sheds load (`tower::load_shed`) is the honest choice. The [backpressure and blocking](/learn/rust/concurrency-and-async/backpressure-and-blocking) lesson covers the bounded-queue side of the same idea.

For your own middleware, write a function and let `axum::middleware::from_fn` make it a layer: `async fn(Request, Next) -> Response`, where `next.run(req).await` calls everything inside. It may return early without calling `next`, change the request on the way in and the response on the way out. `from_fn_with_state(state, f)` adds `State<S>` (and any `FromRequestParts` extractor) before the `Request` argument, which is how this app's CSRF check reads the configured origin. Reach for a hand-written `Service` only when you need `poll_ready`, a custom future, or a layer you will publish as a crate.

The standard layers come from tower-http. Names checked in tower-http 0.6.11 (this course's lesson manifest) and 0.7.1 (this repository), each behind a cargo feature of the same family:

| Layer | Feature | What it does |
|---|---|---|
| `TraceLayer` | `trace` | A `tracing` span per request; logs the response and, for 5xx, a failure |
| `TimeoutLayer::with_status_code` | `timeout` | Fails the request with the given status if no response head arrives in time (`TimeoutLayer::new`, which answered 408, is deprecated since 0.6.7) |
| `CompressionLayer` | `compression-br`, `compression-gzip`, ... | Compresses by `Accept-Encoding`; its default predicate skips images, gRPC and `text/event-stream` |
| `CorsLayer` | `cors` | Answers preflights and sets `Access-Control-*` |
| `RequestBodyLimitLayer` | `limit` | Rejects bodies over a size with 413, however the body is read |
| `SetRequestIdLayer`, `PropagateRequestIdLayer` | `request-id` | Sets `x-request-id` on the request if absent; copies it to the response |

`RequestBodyLimitLayer` and axum's own `DefaultBodyLimit` look alike and are not. `DefaultBodyLimit` reads nothing: it sets the limit (2 MB by default) that axum's body extractors apply when they buffer, so a handler that streams `Body` itself is not covered. `RequestBodyLimitLayer` wraps the body for everyone. tower-http 0.7.0 also added a `CsrfLayer` based on `Sec-Fetch-Site` and an `Origin` allow-list, the scheme Go 1.25 introduced; this app's hand-written `csrf::enforce` predates it.

### Order: the last `.layer` is the outermost

Three `from_fn` layers that print on the way in and out, applied once with `Router::layer` and once through `tower::ServiceBuilder`:

```rust
    println!("Router::layer(a).layer(b).layer(c):");
    let app = route()
        .layer(middleware::from_fn(a))
        .layer(middleware::from_fn(b))
        .layer(middleware::from_fn(c));
    status(app, "/").await;

    println!("ServiceBuilder::new().layer(a).layer(b).layer(c):");
    let app = route().layer(
        ServiceBuilder::new()
            .layer(middleware::from_fn(a))
            .layer(middleware::from_fn(b))
            .layer(middleware::from_fn(c)),
    );
    status(app, "/").await;
```

```text
Router::layer(a).layer(b).layer(c):
  c: request
  b: request
  a: request
  handler
  a: response
  b: response
  c: response
ServiceBuilder::new().layer(a).layer(b).layer(c):
  a: request
  b: request
  c: request
  handler
  c: response
  b: response
  a: response
```

`Router::layer` wraps everything built so far, so the last call is the outermost layer: read the chain bottom-up. `ServiceBuilder` composes its layers first, top to bottom, and the result is applied as one layer. axum's documentation ("Ordering") recommends `ServiceBuilder` for exactly that reason; most codebases, this one included, use chained `.layer` calls and a comment saying which way to read them. Either way, pick one per router.

Order is behaviour, not style. The same two request-id layers in both orders:

```rust
    let set_then_propagate = route()
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid));
    let propagate_then_set = route()
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(PropagateRequestIdLayer::x_request_id());
```

```text
x-request-id, Set outside Propagate: Some("f4d6bb1e-6a36-4401-ac0a-1acafb007dbe")
x-request-id, Propagate outside Set: None
```

When `Propagate` is outside, it looks for the id before `Set` has created one, finds nothing, and copies nothing. Everything compiles, every test that does not look at the header passes, and the support team discovers it when a user reports a failed request and there is no id to search for.

### `route_layer`: only when a route matched

`Router::layer` also wraps the fallback, so it runs for requests that match no route. `route_layer` wraps only the routes already added. For authentication the difference is visible to clients:

```rust
    let layered = route().layer(middleware::from_fn(require_token));
    let route_layered = route().route_layer(middleware::from_fn(require_token));
    println!(
        "GET /nope with layer:       {}",
        status(layered, "/nope").await
    );
    println!(
        "GET /nope with route_layer: {}",
        status(route_layered, "/nope").await
    );
```

```text
GET /nope with layer:       401 Unauthorized
GET /nope with route_layer: 404 Not Found
```

With `layer`, every unknown path answers 401, which tells a scanner nothing useful but tells your own client "log in" for a typo. Use `route_layer` for middleware that depends on the route existing: authentication for a group of routes, and this app's `metrics::stamp_route`, which reads the matched route template (`MatchedPath`) that exists only after routing.

### What it costs

One request through `oneshot`, best of seven rounds of 200,000, on a current-thread runtime (axum 0.8.9, tower-http 0.6.11, tokio 1.54.2, `rustc 1.98.1 -O`, same machine; three runs agreed within 10%):

| Stack | Per request |
|---|---|
| Router and a handler returning `"ok"` | about 450 ns |
| plus three `from_fn` layers that only call `next` | about 880 ns |
| plus `SetRequestId` (a v4 UUID) and `PropagateRequestId` instead | 1.1–1.4 µs |
| plus a 30 s `TimeoutLayer` instead | about 1.05 µs |

A `from_fn` layer costs about 140 ns (it boxes the inner future); generating a UUID and parsing it into a header costs most of a microsecond; a timeout registers and cancels a timer. A dozen layers is tens of microseconds against a request that spends milliseconds in a database. The cost that matters is not CPU but correctness: which layer sees which request, in which state.

### This app's stack, read as a reviewer

```rust repo:crates/api/src/app.rs
    Router::new()
        .nest("/api", api)
        .fallback(get(static_handler))
        .layer(middleware::from_fn(security_headers::apply))
        .layer(CompressionLayer::new().br(true).gzip(true))
        .layer(TimeoutLayer::with_status_code(StatusCode::SERVICE_UNAVAILABLE, Duration::from_secs(240)))
        // Outside the timeout, so a request it cuts off is still recorded
        // (as a 503, counted against the availability objective).
        .layer(middleware::from_fn(crate::middleware::metrics::record))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|req: &Request<Body>| {
                    let request_id = req.headers().get("x-request-id").and_then(|v| v.to_str().ok()).unwrap_or("-");
                    tracing::info_span!("request", method = %req.method(), uri = %req.uri().path(), request_id)
                })
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(middleware::from_fn_with_state(state.clone(), crate::middleware::canonical_host::redirect))
        // Outermost: a client-supplied id is kept only if it is a UUID, so
        // logs cannot be polluted or correlated with attacker-chosen values.
        .layer(middleware::from_fn(crate::middleware::request_id::sanitise))
        .with_state(state)
```

Read bottom-up: sanitise the client's id, redirect old host names, set an id, propagate it, open the trace span, time the request, apply the 240 s timeout, compress, add security headers, then route. The `/api` sub-router adds, outermost first, the 512 KiB body limit, a per-IP rate limit and the CSRF check, plus `stamp_route` as a `route_layer`. [Anatomy of a request](/learn/case-study-ascend/the-system/anatomy-of-a-request) has a row for every layer and what breaks if it moves; three things a reviewer would add:

- **`Set` is outside `Propagate`, and `sanitise` outside both.** The demo above shows the first is necessary. The second matters because `SetRequestId` keeps an id it finds: inside it, the sanitiser would run after a forged id had already been adopted.
- **The canonical-host redirect is outside the request id, the trace span and the metrics.** A 308 to the canonical origin carries no `x-request-id`, writes no log line and is not counted. That is a defensible trade (a redirect does no work), and it is the kind of thing worth a comment, because the next person to debug a redirect loop will look for it in the logs.
- **Responses produced outside `security_headers` do not get its headers.** The timeout's 503 and the redirect are produced by layers outside it. For an empty 503 that costs nothing; for a layer that renders HTML outside it, it would.

## Serving: `axum::serve` and graceful shutdown

```rust
use axum::Router;
use axum::routing::get;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let app = Router::new().route("/healthz", get(|| async { "ok" }));
    let listener = TcpListener::bind("0.0.0.0:8080").await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            tokio::signal::ctrl_c().await.ok();
        })
        .await
}
```

`axum::serve` accepts connections from any listener (generic since 0.8.0) and runs each on hyper, HTTP/1 and, with the `http2` feature, HTTP/2. `with_graceful_shutdown(signal)` stops accepting when the future resolves and waits for open connections to finish, with no deadline. This app's `serve.rs` adds the deadline, because a client that never finishes reading a streamed response would otherwise hold a deploy open forever:

```rust repo:crates/api/src/serve.rs
    let (draining_tx, mut draining) = tokio::sync::watch::channel(false);
    let server = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            shutdown.await;
            let _ = draining_tx.send(true);
        });
    let deadline = async move {
        if draining.wait_for(|started| *started).await.is_ok() {
            tokio::time::sleep(drain_timeout).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        result = server.into_future() => result.map(|()| Drain::Clean),
        () = deadline => Ok(Drain::TimedOut),
    }
```

The timer starts only once the drain starts, and `select!` drops the server when it fires (cancellation is drop; [tasks, cancellation and structured concurrency](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency)). `into_make_service_with_connect_info` makes the peer address available to the rate limiter as `ConnectInfo<SocketAddr>`. Start-up order, signals, health checks and the drain budget against the platform's are [configuration and start-up](/learn/rust/services-in-rust/configuration-and-startup)'s subject.

What axum leaves out is deliberate: no validation beyond what serde enforces, no dependency-injection container (`State`, `FromRef` and constructors in `main` are the whole mechanism), no ORM, settings loader or job queue. Each is a crate you choose, which is why the rest of this module exists.

## What the community settled on, and where it still argues

Settled, across axum's documentation and examples and the services built on it: handlers as plain functions with typed extractors; one `AppState` of cheap handles passed with `with_state`, not globals and not `Extension` for things known at start-up; authentication and tenancy as extractors or route layers; tower-http for the standard layers; one `IntoResponse` error type; routers assembled per module and merged in one place.

On the framework itself, axum is the default for a new service, and the numbers show it. On 13 December 2026 crates.io's recent-downloads figures (the last 90 days) were 203 million for axum, 14.8 million for actix-web, 6.8 million for warp, 2.2 million for rocket, 1.1 million for salvo and 1.0 million for poem. Those figures flatter axum: tonic, the gRPC framework, and much else depend on it, so many of its downloads are transitive. The direction is not in doubt; the ratio is. The serious alternatives:

- **actix-web** (4.23) is mature, fast and widely deployed. It runs on Tokio, but its middleware implements its own `Transform` and `Service` traits, so tower-http layers do not plug in.
- **Rocket** (0.5.4) leans on macros: request guards (its extractors), fairings (lifecycle hooks), forms and configuration built in. Pleasant for a monolith, with a smaller ecosystem.
- **poem** (3.1) and **salvo** (1.3) bundle more, such as salvo's feature flags for HTTP/3, ACME certificates and OpenAPI generation. axum gets OpenAPI from `utoipa` or `aide`.

The reason most teams choose axum is tower. A layer written once works around an axum router, a tonic server or channel and hyper's client, because each is a `Service`. The cost is trait-bound error messages and middleware order you have to reason about. This course's position: axum and tower-http for new services, `from_fn` for application middleware, `ServiceBuilder` or a written-down reading direction for every stack, and a hand-written `Service` only for reusable layers.

## When to break the rule

- **A handler that needs the raw request**: take `Request` or `Bytes` last, for a webhook whose signature covers the exact body bytes.
- **Global state that really is global**: a `static` metrics registry, a compiled `Regex` in a `LazyLock`. They are immutable or internally synchronised and no test needs a second copy. Mutable application data never qualifies.
- **`Extension` for state**: when a layer from another crate expects to find its configuration there, or for a value only some sub-routers carry. Keep it out of everything constructed in `main`.
- **A hand-written `Service`** instead of `from_fn`: a layer you publish, one that needs `poll_ready` (a concurrency limit, a circuit breaker), or the per-request allocation of the boxed future showing up in a profile.

## How it fails in production

**Symptom: after upgrading axum from 0.7 to 0.8, every replica crash-loops at start-up with "Path segments must not start with `:`".** Diagnosis: route strings still use the 0.7 capture syntax, and 0.8 panics on them deliberately when the router is built. It compiled, and the unit tests that build only part of the router passed. Fix: `/{id}` and `/{*rest}` everywhere; and one test that calls the real `app()` builder, so any panic in route registration fails CI rather than the deploy.

**Symptom: one endpoint returns 500 with "Missing request extension" for every request, after a refactor that moved routes between routers.** Diagnosis: the handler reads `Extension<T>`, and the layer that inserts it wraps a different router now (or was added before the route, and `Router::layer` only wraps routes already present). Fix: make construction-time values `State` so the compiler checks them; for genuine per-request extensions, a handler test that sends a request through the real router.

**Symptom: users report failures with no request id, and the requests the support team can find are all successful ones.** Diagnosis: `PropagateRequestIdLayer` inside `SetRequestIdLayer`, or an authentication or rate-limit layer outside both, so rejected and early-returned responses never get the header. Fix: request id outermost (inside only the sanitiser), then tracing, then everything that can reject; and a test that asserts the header on a 401 and a 404, not only on a 200. The first exercise is this bug.

**Symptom: p99 latency for every route rises with request rate on a 32-core host, while the database is idle.** Diagnosis, found with a CPU profile: cache-line contention on reference counts, from cloning a wide `AppState` (or an `Arc` everything shares) in every request on every core; the table above measured a 10x slowdown at eight threads. Fix: `Arc<Inner>` state, and hold `&` references inside a request rather than cloning handles you only read.

## What a reviewer flags

- **An authorisation check written as an `if` inside a handler.** Make it an extractor or a `route_layer` so a missing check is a missing argument or a missing layer.
- **A `static` holding application data, or a service in `Extension` that `main` constructed.** `with_state`, and `FromRef` for the piece the handler needs.
- **A chain of `.layer` calls with no stated reading direction.** Say which way it reads, or use `ServiceBuilder`.
- **Request id, tracing or metrics inside a layer that can reject.** They go outside it, or the rejections vanish from logs and dashboards.
- **Authentication with `layer` on a router with a fallback.** `route_layer`, or unknown paths become 401s.
- **Logic in a route handler**: a query, a loop over rows, a business rule. One service call per handler; the rule lives where a non-HTTP caller can reach it.
- **Route strings with `:` or `*` captures.** axum 0.8 panics on them.
- **`#[axum::debug_handler]` left on every handler.** It is a debugging aid; keep it for the one that does not compile.

## Exercises

```exercise
id: layers-in-the-right-order
title: "Fix it: request ids missing from the responses that need them"
prompt: |
  This service has three middleware functions: `request_id` (keeps the client's `x-request-id` or
  issues `req-1`, `req-2`, ..., puts it in a `RequestId` extension and copies it to the response),
  `access_log` (one line per request, naming its request id) and `require_token`. The comment in
  `app` says what the author meant. The code does something else: a rejected request comes back
  without a request id, the access log never knows the id, `/health` asks for a token, and an
  unknown path answers 401.

  Fix `app` so that the request id is outermost, the access log sees every request with its id,
  authentication applies only to the private routes, `/health` is public and an unknown path is a
  404. The three middleware functions and the handlers are correct: leave them as they are.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path, Request, State};
    use axum::http::{HeaderValue, StatusCode, header};
    use axum::middleware::{self, Next};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::{Extension, Router};

    /// The id of the request being handled, as the `request_id` middleware chose it.
    #[derive(Clone, Debug)]
    pub struct RequestId(pub String);

    #[derive(Clone, Default)]
    pub struct AppState {
        next_id: Arc<AtomicU64>,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl AppState {
        /// The access log so far, one line per request: `"<status> <path> <request id>"`.
        pub fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    /// Keeps a client's `x-request-id` or issues the next `req-N`, makes it
    /// available to everything inside as a `RequestId` extension, and copies it
    /// to the response.
    async fn request_id(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
        let id = match req.headers().get("x-request-id") {
            Some(v) => v.to_str().unwrap_or("invalid").to_owned(),
            None => format!("req-{}", state.next_id.fetch_add(1, Ordering::Relaxed) + 1),
        };
        req.extensions_mut().insert(RequestId(id.clone()));
        let mut res = next.run(req).await;
        if let Ok(value) = HeaderValue::from_str(&id) {
            res.headers_mut().insert("x-request-id", value);
        }
        res
    }

    /// Writes one access-log line per request, with its request id.
    async fn access_log(State(state): State<AppState>, req: Request, next: Next) -> Response {
        let id = match req.extensions().get::<RequestId>() {
            Some(id) => id.0.clone(),
            None => "-".to_owned(),
        };
        let path = req.uri().path().to_owned();
        let res = next.run(req).await;
        let line = format!("{} {path} {id}", res.status().as_u16());
        state.log.lock().unwrap().push(line);
        res
    }

    /// Only requests with the bearer token get through.
    async fn require_token(req: Request, next: Next) -> Response {
        match req.headers().get(header::AUTHORIZATION) {
            Some(v) if v == "Bearer alice-token" => next.run(req).await,
            _ => StatusCode::UNAUTHORIZED.into_response(),
        }
    }

    async fn health() -> &'static str {
        "ok"
    }

    async fn whoami(Extension(RequestId(id)): Extension<RequestId>) -> String {
        format!("alice, in request {id}")
    }

    async fn order(Path(id): Path<u64>) -> String {
        format!("order {id}")
    }

    pub fn app(state: AppState) -> Router {
        let private = Router::new()
            .route("/whoami", get(whoami))
            .route("/orders/{id}", get(order));
        // From the outside in: request id, access log, authentication.
        // `/health` is public.
        Router::new()
            .route("/health", get(health))
            .merge(private)
            .layer(middleware::from_fn_with_state(state.clone(), request_id))
            .layer(middleware::from_fn_with_state(state.clone(), access_log))
            .layer(middleware::from_fn(require_token))
            .with_state(state)
    }
test_file:
  rust: |
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use exercise::*;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    struct Reply {
        status: StatusCode,
        request_id: Option<String>,
        body: String,
    }

    async fn get(app: &axum::Router, uri: &str, token: bool, id: Option<&str>) -> Reply {
        let mut req = Request::get(uri);
        if token {
            req = req.header("authorization", "Bearer alice-token");
        }
        if let Some(id) = id {
            req = req.header("x-request-id", id);
        }
        let res = app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let request_id = res
            .headers()
            .get("x-request-id")
            .map(|v| v.to_str().unwrap().to_owned());
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            request_id,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    #[tokio::test]
    async fn an_authenticated_request_sees_its_request_id() {
        let app = app(AppState::default());
        let r = get(&app, "/whoami", true, None).await;
        assert_eq!(r.status, StatusCode::OK, "body: {}", r.body);
        assert_eq!(r.body, "alice, in request req-1");
        assert_eq!(r.request_id.as_deref(), Some("req-1"));
    }

    #[tokio::test]
    async fn a_rejected_request_still_carries_a_request_id() {
        let app = app(AppState::default());
        let r = get(&app, "/whoami", false, None).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            r.request_id.as_deref(),
            Some("req-1"),
            "a 401 is exactly the response a client needs a request id for"
        );
    }

    #[tokio::test]
    async fn the_access_log_records_every_request_with_its_id() {
        let state = AppState::default();
        let app = app(state.clone());
        get(&app, "/orders/7", true, None).await;
        get(&app, "/orders/7", false, None).await;
        assert_eq!(
            state.log(),
            vec!["200 /orders/7 req-1", "401 /orders/7 req-2"],
            "one line per request, each naming its request id"
        );
    }

    #[tokio::test]
    async fn health_needs_no_token() {
        let app = app(AppState::default());
        let r = get(&app, "/health", false, None).await;
        assert_eq!(r.status, StatusCode::OK, "body: {}", r.body);
        assert_eq!(r.request_id.as_deref(), Some("req-1"));
    }

    #[tokio::test]
    async fn an_unknown_route_is_a_404_not_a_401() {
        let app = app(AppState::default());
        let r = get(&app, "/nope", false, None).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND);
        assert_eq!(r.request_id.as_deref(), Some("req-1"));
    }

    #[tokio::test]
    async fn a_client_supplied_request_id_is_kept() {
        let app = app(AppState::default());
        let r = get(&app, "/whoami", true, Some("client-7")).await;
        assert_eq!(r.status, StatusCode::OK, "body: {}", r.body);
        assert_eq!(r.request_id.as_deref(), Some("client-7"));
        assert_eq!(r.body, "alice, in request client-7");
    }
hints:
  - "`Router::layer` wraps everything built so far, so the last `.layer` call is the outermost. Read the chain from the bottom up."
  - "The access log can only name the request id if `request_id` has already run when it starts: which of the two must be outside the other?"
  - "`route_layer` wraps only the routes already added to that router, not the fallback and not routes merged later. Put `require_token` on the private router."
time_limit_ms: 3000
```

```exercise
id: state-and-identity-as-types
title: "Make it idiomatic: no globals, and authentication as an extractor"
prompt: |
  A port of a small Flask notes service. It works, and every test passes on the grader, where each
  test runs in its own process. Run the same tests with `cargo test` on your machine, where they
  share one process on several threads, and they fail at random, because every router in the
  process shares the same global store. Each handler also parses the `Authorization` header itself.

  The reviewer asks for the shape this lesson builds:

  - application state passed to the router with `with_state` and read with `State`: no `static`
    items, no `LazyLock`, `OnceLock` or `thread_local!`;
  - the caller's identity as an extractor type (implement `FromRequestParts`) that handlers take
    as an argument, so no handler or helper takes a `HeaderMap`.

  Keep the public API (`app()`, `Note`, `NewNote`) and the behaviour. Done when the tests still
  pass, clippy is quiet, and none of the patterns above remains.
languages: [rust]
starter:
  rust: |
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{LazyLock, Mutex};

    use axum::extract::Path;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{delete, get};
    use axum::{Json, Router};
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, Serialize)]
    pub struct Note {
        pub id: u64,
        pub text: String,
    }

    #[derive(Deserialize)]
    pub struct NewNote {
        pub text: String,
    }

    struct Stored {
        owner: String,
        note: Note,
    }

    static NOTES: LazyLock<Mutex<Vec<Stored>>> = LazyLock::new(|| Mutex::new(Vec::new()));
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    fn user_from(headers: &HeaderMap) -> Option<String> {
        let value = headers.get("authorization")?.to_str().ok()?;
        match value.strip_prefix("Bearer ")? {
            "alice-token" => Some("alice".to_owned()),
            "bob-token" => Some("bob".to_owned()),
            _ => None,
        }
    }

    async fn list_notes(headers: HeaderMap) -> Result<Json<Vec<Note>>, StatusCode> {
        let Some(user) = user_from(&headers) else {
            return Err(StatusCode::UNAUTHORIZED);
        };
        let notes = NOTES.lock().unwrap();
        let mine = notes
            .iter()
            .filter(|s| s.owner == user)
            .map(|s| s.note.clone())
            .collect();
        Ok(Json(mine))
    }

    async fn add_note(
        headers: HeaderMap,
        Json(new): Json<NewNote>,
    ) -> Result<(StatusCode, Json<Note>), StatusCode> {
        let Some(user) = user_from(&headers) else {
            return Err(StatusCode::UNAUTHORIZED);
        };
        let note = Note {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            text: new.text,
        };
        NOTES.lock().unwrap().push(Stored {
            owner: user,
            note: note.clone(),
        });
        Ok((StatusCode::CREATED, Json(note)))
    }

    async fn delete_note(headers: HeaderMap, Path(id): Path<u64>) -> StatusCode {
        let Some(user) = user_from(&headers) else {
            return StatusCode::UNAUTHORIZED;
        };
        let mut notes = NOTES.lock().unwrap();
        let before = notes.len();
        notes.retain(|s| !(s.note.id == id && s.owner == user));
        if notes.len() < before {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::NOT_FOUND
        }
    }

    /// A fresh notes service with no notes.
    pub fn app() -> Router {
        NOTES.lock().unwrap().clear();
        NEXT_ID.store(1, Ordering::Relaxed);
        Router::new()
            .route("/notes", get(list_notes).post(add_note))
            .route("/notes/{id}", delete(delete_note))
    }
test_file:
  rust: |
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use exercise::*;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: &str,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        if !body.is_empty() {
            req = req.header("content-type", "application/json");
        }
        let req = req.body(Body::from(body.to_owned())).unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, body)
    }

    async fn add(app: &Router, token: &str, text: &str) -> u64 {
        let body = json!({ "text": text }).to_string();
        let (status, note) = call(app, "POST", "/notes", Some(token), &body).await;
        assert_eq!(status, StatusCode::CREATED, "adding a note: {note}");
        note["id"]
            .as_u64()
            .expect("the created note should have a numeric id")
    }

    #[tokio::test]
    async fn listing_without_a_token_is_401() {
        let (status, _) = call(&app(), "GET", "/notes", None, "").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn an_unknown_token_is_401() {
        let (status, _) = call(&app(), "GET", "/notes", Some("mallory-token"), "").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_note_alice_adds_is_listed_for_alice() {
        let app = app();
        let id = add(&app, "alice-token", "gift wrap").await;
        let (status, notes) = call(&app, "GET", "/notes", Some("alice-token"), "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(notes, json!([{ "id": id, "text": "gift wrap" }]));
    }

    #[tokio::test]
    async fn bob_does_not_see_alices_notes() {
        let app = app();
        add(&app, "alice-token", "gift wrap").await;
        let (status, notes) = call(&app, "GET", "/notes", Some("bob-token"), "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(notes, json!([]));
    }

    #[tokio::test]
    async fn deleting_without_a_token_is_401_and_deletes_nothing() {
        let app = app();
        let id = add(&app, "alice-token", "gift wrap").await;
        let (status, _) = call(&app, "DELETE", &format!("/notes/{id}"), None, "").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (_, notes) = call(&app, "GET", "/notes", Some("alice-token"), "").await;
        assert_eq!(notes.as_array().map(Vec::len), Some(1), "notes: {notes}");
    }

    #[tokio::test]
    async fn bob_cannot_delete_alices_note() {
        let app = app();
        let id = add(&app, "alice-token", "gift wrap").await;
        let (status, _) = call(
            &app,
            "DELETE",
            &format!("/notes/{id}"),
            Some("bob-token"),
            "",
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn alice_can_delete_her_note() {
        let app = app();
        let id = add(&app, "alice-token", "gift wrap").await;
        let (status, _) = call(
            &app,
            "DELETE",
            &format!("/notes/{id}"),
            Some("alice-token"),
            "",
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, notes) = call(&app, "GET", "/notes", Some("alice-token"), "").await;
        assert_eq!(notes, json!([]));
    }
forbid:
  - pattern: '(?:^|[^''\w])static\b'
    message: "No `static` items: pass the store to the router with `with_state` and read it with `State`."
  - pattern: '\b(?:LazyLock|OnceLock|thread_local)\b'
    message: "No lazily initialised globals: application state belongs to the router, so each `app()` gets its own."
  - pattern: '\bHeaderMap\b'
    message: "Read the token in a `FromRequestParts` impl from `parts.headers`, and let handlers take the user as an argument."
hints:
  - "Make a `#[derive(Clone)]` state struct of `Arc`s (the notes behind an `Arc<Mutex<_>>`, the id counter as an `Arc<AtomicU64>`), build it in `app()`, and finish the router with `.with_state(state)`."
  - "`struct CurrentUser(String);` with `impl<S: Send + Sync> FromRequestParts<S> for CurrentUser` and `type Rejection = StatusCode;` can return `Err(StatusCode::UNAUTHORIZED)`."
  - "Body extractors go last: `State`, then `CurrentUser`, then `Path` or `Json`."
time_limit_ms: 3000
```

## Senior signals

- You can state the three conditions for a function to be a handler, read the `Handler<_, _>` error as "one of them failed", and reach for `#[axum::debug_handler]` to find which.
- You make identity and tenancy argument types, so a missing authorisation check is a missing argument or a missing `route_layer`, visible in review.
- You pass construction-time dependencies as `State` (with `FromRef` for the parts) because the compiler checks them, and reserve `Extension` for what middleware learns per request.
- You read a `.layer` chain bottom-up, know `ServiceBuilder` reads top-down, and put request ids and tracing outside every layer that can reject.
- You can say what a tower `Service` adds to an async function (`poll_ready`, backpressure), why axum's router ignores it, and when that matters.
- You know what a layer costs (about 140 ns for `from_fn`, under a microsecond for most tower-http layers, measured) and that order, not cost, is where middleware goes wrong.
- You choose axum because of tower's shared middleware, and can say what actix-web, Rocket, poem and salvo would give or cost a team instead.

## Check yourself

```quiz
- q: |-
    A request for `/` reaches this router. Which line is printed first?

    ```rust
    use axum::extract::Request;
    use axum::middleware::{self, Next};
    use axum::response::Response;
    use axum::{Router, routing::get};

    async fn auth(req: Request, next: Next) -> Response {
        println!("auth");
        next.run(req).await
    }

    async fn log(req: Request, next: Next) -> Response {
        println!("log");
        next.run(req).await
    }

    pub fn app() -> Router {
        Router::new()
            .route("/", get(|| async { "ok" }))
            .layer(middleware::from_fn(auth))
            .layer(middleware::from_fn(log))
    }
    ```
  options: ["Neither: `from_fn` layers run only after the handler", "`log`, because the last `.layer` call is the outermost", "`auth`, because layers run in the order they are added", "Both at once, because layers are run concurrently"]
  answer: 1
  explanation: >-
    Router::layer wraps everything built so far, so the last call is the outermost layer and sees the request first: log, then auth, then the handler. ServiceBuilder is the one that reads top to bottom. from_fn middleware runs code before next.run (on the way in) and after it (on the way out); nothing runs concurrently.
- q: |-
    What happens when you build this?

    ```rust fails
    use axum::extract::Path;
    use axum::{Router, routing::post};

    async fn upload(body: String, Path(id): Path<u64>) -> String {
        format!("{id}: {} bytes", body.len())
    }

    pub fn app() -> Router {
        Router::new().route("/files/{id}", post(upload))
    }
    ```
  options: ["It fails: `Path` cannot be used together with a body extractor", "It compiles; axum reorders the extractors by kind at run time", "It compiles, then answers 500 because the body was read first", "It fails: the `Handler` bound is unmet, as `String` must be last"]
  answer: 3
  explanation: >-
    String consumes the body, so it implements FromRequest but not FromRequestParts, and only the last argument may be a FromRequest extractor. The compiler reports that the function does not implement Handler, at the route; #[axum::debug_handler] names the argument. axum never reorders extractors: they run left to right, and Path works fine alongside a body extractor that comes last.
- q: |-
    A service is upgraded from axum 0.7 to 0.8 and still contains this. What happens?

    ```rust
    use axum::extract::Path;
    use axum::{Router, routing::get};

    async fn user(Path(id): Path<u64>) -> String {
        format!("user {id}")
    }

    pub fn app() -> Router {
        Router::new().route("/users/:id", get(user))
    }
    ```
  options: ["It compiles and works as before, with a deprecation warning", "It compiles and matches only the literal path `/users/:id`", "It fails to compile, because `:id` is no longer valid syntax", "It compiles, and `app()` panics when the router is built"]
  answer: 3
  explanation: >-
    axum 0.8 changed captures to /{id}, and to avoid a silent change in behaviour it panics when a route segment starts with a colon, at route registration, unless the router opts out with without_v07_checks (after which the literal match is what you get). Route strings are ordinary &str values, so nothing fails at compile time. A test that builds the real router catches it before a deploy does.
- q: |-
    Reviewing a new endpoint, which change would you ask for?

    ```rust
    async fn report(
        Extension(_db): Extension<PgPool>,
        Extension(config): Extension<Arc<Config>>,
        CurrentUser(user): CurrentUser,
    ) -> Json<Report> {
        let region = config.region.clone();
        Json(Report { region, user })
    }

    pub fn app(pool: PgPool, config: Config) -> Router {
        Router::new()
            .route("/report", get(report))
            .layer(Extension(pool))
            .layer(Extension(Arc::new(config)))
    }
    ```
  options: ["Replace `Arc<Config>` with `Config`, since `Extension` clones anyway", "Move `CurrentUser` first, since extractors that can fail must lead", "Nothing: `Extension` and `State` are interchangeable in axum 0.8", "Put the pool and config in `AppState` and read them with `State`"]
  answer: 3
  explanation: >-
    Values built in main are state. With State, a router that lacks them has type Router<AppState> and cannot be served, so the mistake is a compile error; with Extension, a missing layer is a 500 on every request to the route, found at run time. The order among FromRequestParts extractors is free, and dropping the Arc would deep-copy the config on every request.
- q: >-
    Authentication middleware is added to an API router with Router::layer, and the router has a fallback that answers 404. An unauthenticated client requests a path that does not exist. What does it get, and what would route_layer change?
  options: ["401 with layer; 404 with route_layer, which wraps only matched routes", "404 with layer; 401 with route_layer, which also wraps the fallback", "401 either way, because authentication always runs before routing", "404 either way, because unknown paths never reach any middleware"]
  answer: 0
  explanation: >-
    Router::layer wraps the fallback as well, so the authentication check runs, fails and answers 401 before the fallback is reached. route_layer wraps only the routes already added, so an unmatched path goes straight to the fallback and gets 404. That is also why per-route work such as reading MatchedPath belongs in a route_layer.
```
