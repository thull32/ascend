//! The HTTP service (feature `server`): token, routes, wire format.
#![cfg(feature = "server")]
use std::path::PathBuf;

use ascend_builder::service::{drain_window, router, serve};
use ascend_builder::{BuildOutput, Builder, Options};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

const TOKEN: &str = "a-token-of-at-least-thirty-two-characters";

fn builder() -> Option<Builder> {
    builder_with(Options::default())
}

fn builder_with(options: Options) -> Option<Builder> {
    let dir = std::env::var("BUILDER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/builder"));
    match Builder::load(&dir, options) {
        Ok(b) => Some(b),
        Err(e) if std::env::var_os("BUILDER_REQUIRED").is_none() => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn post(token: Option<&str>, body: &str) -> Request<Body> {
    let mut req = Request::post("/build").header("content-type", "application/json");
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    req.body(Body::from(body.to_string())).unwrap()
}

const JOB: &str = r#"{"language":"go","source":"package exercise\n\nfunc Add(a, b int) int {\n\treturn a + b\n}\n","tests":"package exercise\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tif Add(2, 3) != 5 {\n\t\tt.Fatal(\"wrong\")\n\t}\n}\n"}"#;

#[tokio::test]
async fn builds_need_the_token() {
    let Some(b) = builder() else { return };
    let app = router(b, TOKEN);
    for token in [None, Some("wrong"), Some(&TOKEN[1..])] {
        let res = app.clone().oneshot(post(token, JOB)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{token:?}");
    }
    // The token is checked before the body.
    let res = app.clone().oneshot(post(None, "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = app.clone().oneshot(post(Some(TOKEN), "{}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let res = app.clone().oneshot(Request::get("/healthz").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app.oneshot(post(Some(TOKEN), JOB)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let out: BuildOutput = serde_json::from_slice(&body).unwrap();
    assert!(out.diagnostics.is_empty(), "{:#?}", out.diagnostics);
    assert!(out.wasm.unwrap().starts_with(b"\0asm"));
}

// ---------- Shutdown ----------

/// One HTTP/1.1 request on a fresh connection; the status and body, or
/// `None` if the connection was refused or closed without a reply.
async fn raw_post(addr: std::net::SocketAddr, body: String) -> Option<(u16, String)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.ok()?;
    let head = format!(
        "POST /build HTTP/1.1\r\nhost: builder\r\nauthorization: Bearer {TOKEN}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.ok()?;
    stream.write_all(body.as_bytes()).await.ok()?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).await.ok()?;
    let reply = String::from_utf8_lossy(&reply).into_owned();
    let status = reply.split(' ').nth(1)?.parse().ok()?;
    let body = reply.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    Some((status, body))
}

/// A Rust build that spends about a second in constant evaluation.
fn slow_job(tag: &str) -> String {
    let source = format!(
        "#![allow(long_running_const_eval)]\npub const SPIN: u64 = {{\n    let mut i = 0u64;\n    let mut s = 0u64;\n    while i < 600_000 {{\n        s = s.wrapping_add(i);\n        i += 1;\n    }}\n    s\n}};\n// {tag} {}\n",
        std::process::id()
    );
    let tests = "#[test]\nfn spins() {\n    assert!(exercise::SPIN > 0);\n}\n";
    serde_json::json!({ "language": "rust", "source": source, "tests": tests }).to_string()
}

/// A deploy's SIGTERM while a build runs: the build finishes and its reply
/// is delivered; a build still queued is refused with 503 (it could not
/// also finish within the drain window); then the server stops.
#[tokio::test]
async fn a_build_in_flight_at_shutdown_completes_and_is_answered() {
    let Some(b) = builder_with(Options { slots: 1, ..Options::default() }) else { return };
    assert_eq!(drain_window(b.options()), b.options().build_timeout + std::time::Duration::from_secs(5));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    // The server on its own runtime, dropped when `serve` returns, as the
    // binary's is when `main` does: whatever is still open is cut off then.
    let server = {
        let b = b.clone();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
            let served = runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                serve(listener, b, TOKEN, async {
                    let _ = stopped.await;
                })
                .await
            });
            runtime.shutdown_timeout(std::time::Duration::ZERO);
            served
        })
    };

    let running = tokio::spawn(async move {
        let reply = raw_post(addr, slow_job("running")).await;
        (reply, std::time::Instant::now())
    });
    let started = std::time::Instant::now();
    while b.slots().0 == 0 {
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "the build never started");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let queued = tokio::spawn(raw_post(addr, slow_job("queued")));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(b.slots().0, 1, "the first build is still running when the signal comes");
    let signalled = std::time::Instant::now();
    stop.send(()).unwrap();

    let (reply, answered) = running.await.unwrap();
    let (status, body) = reply.expect("a reply");
    assert_eq!(status, 200, "{body}");
    assert!(answered > signalled, "the reply came after the shutdown signal");
    let out: BuildOutput = serde_json::from_str(&body).unwrap();
    assert!(out.wasm.is_some(), "{:?}", out.diagnostics);

    let (status, _) = queued.await.unwrap().expect("a reply");
    assert_eq!(status, 503);

    let finished =
        tokio::time::timeout(drain_window(b.options()), tokio::task::spawn_blocking(move || server.join())).await;
    assert!(matches!(finished, Ok(Ok(Ok(Ok(()))))), "the server stops once the build is answered");
    assert!(tokio::net::TcpStream::connect(addr).await.is_err(), "no new connections after shutdown");
}
