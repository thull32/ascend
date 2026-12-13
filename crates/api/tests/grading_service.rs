//! The grading service (`ascend-api --serve-grader`) and the API's client for
//! it, over a real socket. Needs the grader runtimes (see crates/grader/tests).
use std::path::PathBuf;
use std::time::Duration;

use ascend_api::grading_service::RUN_BODY_LIMIT;
use ascend_core::services::grading::RemoteGrader;
use ascend_grader::{Expected, GradeError, Grader, Job, Language, Options, ProgramJob, TestHarness};
use serde_json::json;

fn grader(options: Options) -> Option<Grader> {
    let dir = std::env::var("GRADER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/grader"));
    match Grader::load(&dir, options) {
        Ok(g) => Some(g),
        Err(e) if std::env::var_os("GRADER_REQUIRED").is_none() => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

const TOKEN: &str = "a-test-token-that-is-long-enough-to-pass";

async fn start(g: Grader) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = ascend_api::grading_service::router(g, TOKEN);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// The status of a `POST /run` written by hand on a fresh connection: the
/// head, declaring `content_length` bytes, then `body` (possibly fewer),
/// then the response is read. Fails if no response comes within 30 s.
async fn raw_post_status(url: &str, token: Option<&str>, content_length: usize, body: &[u8]) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let addr = url.strip_prefix("http://").unwrap();
    let exchange = async {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let auth = token.map(|t| format!("authorization: Bearer {t}\r\n")).unwrap_or_default();
        let head = format!(
            "POST /run HTTP/1.1\r\nhost: grader\r\n{auth}content-type: application/json\r\n\
             content-length: {content_length}\r\nconnection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
        // The status line is all that is needed; the connection may stay
        // open (a body was declared and not sent), so read up to it only.
        let mut reply = Vec::new();
        let mut buf = [0u8; 1024];
        while !reply.windows(2).any(|w| w == b"\r\n") {
            let n = stream.read(&mut buf).await.unwrap();
            assert!(n > 0, "closed without a response: {:?}", String::from_utf8_lossy(&reply));
            reply.extend_from_slice(&buf[..n]);
        }
        let reply = String::from_utf8_lossy(&reply).into_owned();
        reply.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or_else(|| panic!("not a response: {reply:?}"))
    };
    tokio::time::timeout(Duration::from_secs(30), exchange).await.expect("no response within 30 s")
}

fn job(code: &str) -> Job {
    Job {
        language: Language::Python,
        code: code.into(),
        entry: "add".into(),
        cases: vec![vec![json!(1), json!(2)], vec![json!(2), json!(2)]],
        expected: vec![Expected { value: json!(3), any_order: false }, Expected { value: json!(4), any_order: false }],
        time_limit: Duration::from_secs(1),
    }
}

#[tokio::test]
async fn the_api_grades_through_the_service() {
    let Some(g) = grader(Options::default()) else { return };
    let url = start(g).await;
    let remote = RemoteGrader::new(&url, TOKEN.to_string().into()).unwrap();
    let outcome = remote.run(job("def add(a, b):\n    return a + b\n")).await.unwrap();
    assert_eq!(outcome.passed, vec![true, true]);
    let outcome = remote.run(job("def add(a, b):\n    return a * b\n")).await.unwrap();
    assert_eq!(outcome.passed, vec![false, true]);
}

#[tokio::test]
async fn the_service_refuses_callers_without_the_token() {
    let Some(g) = grader(Options::default()) else { return };
    let url = start(g).await;
    for token in ["wrong-token-wrong-token-wrong-token-xx", ""] {
        let remote = RemoteGrader::new(&url, token.to_string().into()).unwrap();
        match remote.run(job("def add(a, b):\n    return a + b\n")).await {
            Err(GradeError::Internal(e)) => assert!(e.contains("401"), "{e}"),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
    let health = reqwest::get(format!("{url}/healthz")).await.unwrap();
    assert!(health.status().is_success(), "health needs no token");
}

#[tokio::test]
async fn a_full_service_answers_busy_and_the_client_retries_then_reports_it() {
    let Some(g) = grader(Options { slots: 1, queue_timeout: Duration::from_millis(50), ..Options::default() }) else {
        return;
    };
    let url = start(g).await;
    let remote = RemoteGrader::new(&url, TOKEN.to_string().into()).unwrap();
    let mut slow = job("def add(a, b):\n    while True:\n        pass\n");
    slow.time_limit = Duration::from_millis(400);
    let busy = remote.clone();
    let (first, second) = tokio::join!(remote.run(slow.clone()), async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        busy.run(job("def add(a, b):\n    return a + b\n")).await
    });
    assert!(first.is_ok(), "{first:?}");
    assert!(matches!(second, Err(GradeError::Busy)), "{second:?}");
}

#[tokio::test]
async fn a_replica_that_drops_the_request_is_retried_with_the_trace_context() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // A stand-in for the service: the first connection is dropped after the
    // request arrives (a replica dying mid-request); the second is answered.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut seen = Vec::new();
        for attempt in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 64 * 1024];
            let n = socket.read(&mut buf).await.unwrap();
            seen.push(String::from_utf8_lossy(&buf[..n]).to_lowercase());
            if attempt == 1 {
                let body =
                    r#"{"compile_error":null,"cases":[],"passed":[true],"stopped":null,"budget":1000,"elapsed":5}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
        }
        seen
    });
    fn trace() -> Vec<(String, String)> {
        vec![("traceparent".into(), "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01".into())]
    }
    let remote = RemoteGrader::new(&url, TOKEN.to_string().into()).unwrap().with_trace_headers(trace);
    let outcome = remote.run(job("def add(a, b):\n    return a + b\n")).await.unwrap();
    assert_eq!(outcome.passed, vec![true]);
    let seen = server.await.unwrap();
    assert_eq!(seen.len(), 2, "the dropped request was retried");
    assert!(seen[1].contains("traceparent: 00-4bf92f3577b34da6a3ce929d0e0e4736-"), "{}", seen[1]);
}

/// A hand-assembled WASI module whose `_start` writes `stdout` and returns,
/// padded with a custom section of `padding` bytes. Saves the service tests
/// a toolchain; the real test binaries are covered in crates/grader.
fn wasi_module(stdout: &str, padding: usize) -> Vec<u8> {
    fn leb(mut n: usize, out: &mut Vec<u8>) {
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }
    fn section(id: u8, content: &[u8], out: &mut Vec<u8>) {
        out.push(id);
        leb(content.len(), out);
        out.extend_from_slice(content);
    }
    fn name(n: &str, out: &mut Vec<u8>) {
        leb(n.len(), out);
        out.extend_from_slice(n.as_bytes());
    }
    let text = stdout.as_bytes();
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    section(1, &[2, 0x60, 0, 0, 0x60, 4, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f], &mut m);
    let mut imports = vec![1];
    name("wasi_snapshot_preview1", &mut imports);
    name("fd_write", &mut imports);
    imports.extend([0, 1]);
    section(2, &imports, &mut m);
    section(3, &[1, 0], &mut m);
    section(5, &[1, 0, 1], &mut m);
    let mut exports = vec![2];
    name("_start", &mut exports);
    exports.extend([0, 1]);
    name("memory", &mut exports);
    exports.extend([2, 0]);
    section(7, &exports, &mut m);
    // fd_write(1, iovs = 0, 1 iovec, nwritten = 8); drop the errno.
    section(10, &[1, 13, 0, 0x41, 1, 0x41, 0, 0x41, 1, 0x41, 8, 0x10, 0, 0x1a, 0x0b], &mut m);
    let len = u8::try_from(text.len()).unwrap();
    let mut data = vec![2, 0, 0x41, 0, 0x0b, 8, 16, 0, 0, 0, len, 0, 0, 0, 0, 0x41, 16, 0x0b, len];
    data.extend(text);
    section(11, &data, &mut m);
    if padding > 0 {
        let mut custom = Vec::new();
        name("padding", &mut custom);
        custom.resize(custom.len() + padding, 0);
        section(0, &custom, &mut m);
    }
    m
}

fn program(stdout: &str, padding: usize) -> ProgramJob {
    ProgramJob {
        harness: TestHarness::Libtest,
        wasm: wasi_module(stdout, padding),
        tests: vec!["t".into(), "u".into()],
        time_limit: Duration::from_secs(1),
    }
}

#[tokio::test]
async fn the_api_runs_test_binaries_through_the_service() {
    let Some(g) = grader(Options::default()) else { return };
    let url = start(g).await;
    let remote = RemoteGrader::new(&url, TOKEN.to_string().into()).unwrap();
    let outcome = remote.run_program(program("test t ... ok\n", 0)).await.unwrap();
    assert_eq!(outcome.load_error, None);
    assert_eq!(outcome.tests.iter().map(|t| t.passed).collect::<Vec<_>>(), [true, false]);
    // What the learner is shown: `t`'s own report line is framing; for `u`
    // it is another test's line, so it stays.
    assert_eq!(outcome.tests[0].output, "");
    assert_eq!(outcome.tests[1].output, "test t ... ok");
    // Bigger than /grade's 4 MiB limit: /run takes modules up to 32 MiB.
    let outcome = remote.run_program(program("test t ... ok\n", 12 << 20)).await.unwrap();
    assert_eq!(outcome.load_error, None);
    assert_eq!(outcome.tests.iter().map(|t| t.passed).collect::<Vec<_>>(), [true, false]);
    // A refused module is an answer, not a failure.
    let mut garbage = program("", 0);
    garbage.wasm = b"not wasm".to_vec();
    let outcome = remote.run_program(garbage).await.unwrap();
    assert!(outcome.load_error.is_some_and(|e| e.contains("not a WebAssembly module")));
}

#[tokio::test]
async fn run_refuses_callers_without_the_token_before_reading_the_body() {
    let Some(g) = grader(Options::default()) else { return };
    let url = start(g).await;
    for token in ["wrong-token-wrong-token-wrong-token-xx", ""] {
        let remote = RemoteGrader::new(&url, token.to_string().into()).unwrap();
        match remote.run_program(program("test t ... ok\n", 0)).await {
            Err(GradeError::Internal(e)) => assert!(e.contains("401"), "{e}"),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
    let client = reqwest::Client::new();
    let r = client.post(format!("{url}/run")).body("{}").send().await.unwrap();
    assert_eq!(r.status(), 401, "no Authorization header");
    // Without the token, the answer comes before the body: the request
    // declares more than the limit and sends none of it, so a service that
    // read (or buffered, or parsed) the body would wait for it instead.
    let over = RUN_BODY_LIMIT + 1;
    for token in [None, Some("wrong-token-wrong-token-wrong-token-xx")] {
        assert_eq!(raw_post_status(&url, token, over, b"").await, 401, "{token:?}");
    }
    // With it, a body over the limit is read up to the limit and refused.
    // All of it is sent before the response is read: the service reads
    // every byte (the last one is what crosses the limit), so it never
    // closes on unread data, which would reset the connection.
    assert_eq!(raw_post_status(&url, Some(TOKEN), over, &vec![b' '; over]).await, 413);
    let r = client.post(format!("{url}/run")).bearer_auth(TOKEN).body("{\"harness\": \"cobol\"}").send().await.unwrap();
    assert_eq!(r.status(), 422);
}
