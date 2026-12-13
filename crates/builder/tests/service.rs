//! The HTTP service (feature `server`): token, routes, wire format.
#![cfg(feature = "server")]
use std::path::PathBuf;

use ascend_builder::service::router;
use ascend_builder::{BuildOutput, Builder, Options};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

const TOKEN: &str = "a-token-of-at-least-thirty-two-characters";

fn builder() -> Option<Builder> {
    let dir = std::env::var("BUILDER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/builder"));
    match Builder::load(&dir, Options::default()) {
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
