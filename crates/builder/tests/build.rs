//! The builder against real toolchains. Needs `make builder` (or BUILDER_DIR);
//! skipped when the workspace is absent unless BUILDER_REQUIRED is set, as
//! it is in CI.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ascend_builder::{
    BuildOutput, BuildRequest, Builder, Diagnostic, DiagnosticFile, Language, MAX_FILE_BYTES, Options, Severity,
};

fn dir() -> PathBuf {
    std::env::var("BUILDER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/builder"))
}

fn builder_with(options: Options) -> Option<Builder> {
    match Builder::load(&dir(), options) {
        Ok(b) => Some(b),
        Err(e) if std::env::var_os("BUILDER_REQUIRED").is_none() => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn builder() -> Option<Builder> {
    builder_with(Options { slots: 8, ..Options::default() })
}

fn req(language: Language, source: &str, tests: &str) -> BuildRequest {
    BuildRequest { language, source: source.into(), tests: tests.into(), lints: vec![] }
}

async fn build(b: &Builder, r: BuildRequest) -> BuildOutput {
    let started = Instant::now();
    let out = b.build(r).await.expect("build");
    eprintln!("built in {} ms (wall {} ms)", out.elapsed_ms, started.elapsed().as_millis());
    out
}

fn codes(out: &BuildOutput) -> Vec<&str> {
    out.diagnostics.iter().filter_map(|d| d.code.as_deref()).collect()
}

fn errors(out: &BuildOutput) -> Vec<&Diagnostic> {
    out.diagnostics.iter().filter(|d| d.severity == Severity::Error).collect()
}

/// A successful build: a wasm module and nothing to report.
fn assert_clean(out: &BuildOutput) {
    assert!(out.diagnostics.is_empty(), "{:#?}", out.diagnostics);
    let wasm = out.wasm.as_deref().expect("wasm");
    assert!(wasm.starts_with(b"\0asm"), "not wasm");
}

/// No server path leaks into what the learner sees.
fn assert_scrubbed(out: &BuildOutput) {
    let dir = std::path::absolute(dir()).unwrap().to_string_lossy().into_owned();
    for d in &out.diagnostics {
        for text in [&d.rendered, &d.message] {
            assert!(!text.contains(&dir) && !text.contains("/jobs/"), "server path in {text}");
        }
    }
}

// ---------- Rust ----------

const RUST_ADD: &str = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n";
const RUST_ADD_TESTS: &str = "use exercise::*;\n\n#[test]\nfn adds() {\n    assert_eq!(add(2, 3), 5);\n}\n";

#[tokio::test]
async fn rust_passing_build_returns_wasm() {
    let Some(b) = builder() else { return };
    let out = build(&b, req(Language::Rust, RUST_ADD, RUST_ADD_TESTS)).await;
    assert_clean(&out);
    eprintln!("trivial Rust test binary: {} bytes", out.wasm.as_ref().unwrap().len());
}

#[tokio::test]
async fn rust_compile_error_points_into_the_learners_file() {
    let Some(b) = builder() else { return };
    let source = "pub fn add(a: i32, b: i32) -> i32 {\n    a + c\n}\n";
    let out = build(&b, req(Language::Rust, source, RUST_ADD_TESTS)).await;
    assert!(out.wasm.is_none());
    let e = errors(&out);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert_eq!((e[0].file, e[0].line, e[0].column, e[0].end_column), (DiagnosticFile::Source, 2, 9, 10));
    assert_eq!(e[0].code.as_deref(), Some("E0425"));
    assert!(e[0].rendered.contains("--> src/lib.rs:2:9"), "{}", e[0].rendered);
    assert!(!e[0].message.contains('\n'));
    assert_scrubbed(&out);
}

#[tokio::test]
async fn rust_warnings_and_clippy_defaults_come_back_with_codes() {
    let Some(b) = builder() else { return };
    let source = "pub fn sum(v: &[i32]) -> i32 {\n    let unused = 3;\n    let mut s = 0;\n    for i in 0..v.len() {\n        s += v[i];\n    }\n    s\n}\n";
    let tests = "use exercise::*;\n#[test]\nfn sums() { assert_eq!(sum(&[1, 2]), 3); }\n";
    let out = build(&b, req(Language::Rust, source, tests)).await;
    assert!(out.wasm.is_some(), "warnings do not stop the build: {:#?}", out.diagnostics);
    let unused = out.diagnostics.iter().find(|d| d.code.as_deref() == Some("unused_variables")).expect("unused");
    assert_eq!(
        (unused.severity, unused.file, unused.line, unused.column),
        (Severity::Warning, DiagnosticFile::Source, 2, 9)
    );
    let range =
        out.diagnostics.iter().find(|d| d.code.as_deref() == Some("clippy::needless_range_loop")).expect("clippy");
    assert_eq!((range.severity, range.line), (Severity::Warning, 4));
    assert_scrubbed(&out);
}

/// The learner's file may not switch the judged lints off: every `allow`
/// or `expect` it contains is a warning of its own (code `lint_silenced`),
/// which fails the lint check whatever it silenced.
#[tokio::test]
async fn rust_lint_silencing_attributes_are_reported_wherever_they_come_from() {
    let Some(b) = builder() else { return };
    let tests = "#[test]\nfn t() {\n    assert_eq!(exercise::f(Some(1)), 1);\n}\n";
    let unused = "pub fn f(o: Option<u8>) -> u8 {\n    let x = 1;\n    o.unwrap_or(0)\n}\n";
    let unwrap = "pub fn f(o: Option<u8>) -> u8 {\n    o.unwrap()\n}\n";
    // Name, the learner's file, requested lints, where it is reported, what.
    type Case = (&'static str, String, &'static [&'static str], (u32, u32), &'static str);
    let cases: [Case; 8] = [
        ("inner allow", format!("#![allow(clippy::all)]\n{unused}"), &[], (1, 10), "allow(clippy::all)"),
        ("outer allow", format!("#[allow(unused)]\n{unused}"), &[], (1, 9), "allow(unused)"),
        (
            "requested lint",
            format!("#[expect(clippy::unwrap_used)]\n{unwrap}"),
            &["clippy::unwrap_used"],
            (1, 10),
            "expect(clippy::unwrap_used)",
        ),
        (
            "with a reason",
            format!("#[expect(unused_variables, reason = \"later\")]\n{unused}"),
            &[],
            (1, 10),
            "expect(unused_variables)",
        ),
        (
            "cfg_attr",
            format!("#[cfg_attr(all(), allow(unused_variables))]\n{unused}"),
            &[],
            (1, 25),
            "allow(unused_variables)",
        ),
        (
            "inner cfg_attr",
            format!("#![cfg_attr(not(test), allow(unused_variables))]\n{unused}"),
            &[],
            (1, 30),
            "allow(unused_variables)",
        ),
        (
            "inside a function",
            "pub fn f(o: Option<u8>) -> u8 {\n    #![allow(unused_variables)]\n    let x = 1;\n    o.unwrap_or(0)\n}\n"
                .into(),
            &[],
            (2, 14),
            "allow(unused_variables)",
        ),
        // Built by the learner's own macro from an identifier: no `#[allow`
        // in the text, but the compiler sees it.
        (
            "macro-built",
            format!(
                "macro_rules! q {{\n    ($a:ident, $i:item) => {{ #[$a(unused_variables)] $i }};\n}}\nq!(allow, {});\n",
                unused.trim_end()
            ),
            &[],
            (2, 35),
            "allow(unused_variables)",
        ),
    ];
    for (name, source, lints, at, attribute) in cases {
        let mut r = req(Language::Rust, &source, tests);
        r.lints = lints.iter().map(|l| l.to_string()).collect();
        let out = build(&b, r).await;
        let silenced: Vec<_> = out.diagnostics.iter().filter(|d| d.code.as_deref() == Some("lint_silenced")).collect();
        assert_eq!(silenced.len(), 1, "{name}: {:#?}", out.diagnostics);
        let d = silenced[0];
        assert_eq!((d.severity, d.file, (d.line, d.column)), (Severity::Warning, DiagnosticFile::Source, at), "{name}");
        assert_eq!(
            d.message,
            format!(
                "This exercise judges your code by its warnings: remove `{attribute}`, which switches some of them off."
            ),
            "{name}"
        );
        assert!(d.rendered.contains(&format!("--> src/lib.rs:{}:{}", at.0, at.1)), "{name}: {}", d.rendered);
        // A warning: the tests still run, and the lint check fails.
        assert!(out.wasm.is_some(), "{name}: {:#?}", out.diagnostics);
    }
}

/// `allow`s that a dependency's macro or derive puts in its own expansion
/// are its author's, not the learner's, and keep working: `tokio::select!`
/// binds each branch's pattern a second time under `#[allow(unused_variables)]`.
#[tokio::test]
async fn rust_dependencies_macros_and_derives_build_clean() {
    let Some(b) = builder() else { return };
    let tests = "#[test]\nfn t() {}\n";
    let cases = [
        ("tokio::select! (a reference solution)", SELECT_SOLUTION),
        ("join!, try_join!, pin!, futures::select!", MACROS),
        ("thiserror and serde derives", DERIVES),
    ];
    for (name, source) in cases {
        let out = build(&b, req(Language::Rust, source, tests)).await;
        assert!(out.diagnostics.is_empty(), "{name}: {:#?}", out.diagnostics);
        assert!(out.wasm.is_some(), "{name}");
    }
}

/// Requested lints fire on the learner's code inside the macros they call.
/// (Code a learner's own `macro_rules!` generates is linted as clippy lints
/// it anywhere: rustc's lints fire in it, and clippy, like `cargo clippy`,
/// skips most of its lints inside macro expansions.)
#[tokio::test]
async fn rust_requested_lints_fire_inside_macro_arguments() {
    let Some(b) = builder() else { return };
    let tests = "#[test]\nfn t() {}\n";
    let cases = [
        ("println!", "pub fn f(x: Option<u8>) {\n    println!(\"{}\", x.unwrap());\n}\n", 2),
        (
            "select!",
            "pub async fn f(x: Option<u8>) -> u8 {\n    tokio::select! {\n        v = std::future::ready(x) => v.unwrap(),\n    }\n}\n",
            3,
        ),
    ];
    for (name, source, line) in cases {
        let mut r = req(Language::Rust, source, tests);
        r.lints = vec!["clippy::unwrap_used".into()];
        let out = build(&b, r).await;
        let found: Vec<_> = out.diagnostics.iter().map(|d| (d.code.as_deref().unwrap_or(""), d.file, d.line)).collect();
        assert_eq!(found, [("clippy::unwrap_used", DiagnosticFile::Source, line)], "{name}: {:#?}", out.diagnostics);
    }
    // Clippy's deny-by-default correctness lints still fail the lint check.
    let out = build(&b, req(Language::Rust, "pub fn same(a: u32) -> bool {\n    a == a\n}\n", tests)).await;
    assert!(codes(&out).contains(&"clippy::eq_op"), "{:#?}", out.diagnostics);
    assert!(out.diagnostics.iter().all(|d| d.severity == Severity::Warning));
}

const SELECT_SOLUTION: &str = r#"use bytes::{Buf, BytesMut};
use std::io;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::{Instant, interval_at};

pub async fn read_frames<R, F>(mut conn: R, every: Duration, mut heartbeat: F) -> io::Result<Vec<u64>>
where
    R: AsyncRead + Unpin,
    F: FnMut(),
{
    let mut frames = Vec::new();
    let mut buf = BytesMut::with_capacity(64);
    let mut ticks = interval_at(Instant::now() + every, every);
    loop {
        while buf.len() >= 8 {
            frames.push(buf.get_u64());
        }
        tokio::select! {
            res = conn.read_buf(&mut buf) => match res? {
                0 if buf.is_empty() => return Ok(frames),
                0 => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "connection closed in the middle of a frame",
                    ));
                }
                _ => {}
            },
            _ = ticks.tick() => heartbeat(),
        }
    }
}
"#;

const MACROS: &str = r#"use futures::FutureExt;
use std::future::ready;

pub async fn all() -> Result<u8, std::io::Error> {
    let (a, b) = tokio::join!(ready(1u8), ready(2u8));
    let (c, d) = tokio::try_join!(async { Ok::<u8, std::io::Error>(3) }, async { Ok(4) })?;
    let fut = ready(5u8);
    tokio::pin!(fut);
    let e = (&mut fut).await;
    let mut x = ready(6u8).fuse();
    let mut y = ready(7u8).fuse();
    let g = futures::select! { v = x => v, w = y => w };
    let h = tokio::select! { v = ready(8u8) => v, else => 0 };
    Ok(a + b + c + d + e + g + h)
}
"#;

const DERIVES: &str = r#"#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("bad input: {0}")]
    Bad(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub user_id: u32,
    #[serde(default)]
    pub tags: Vec<String>,
}
"#;

#[tokio::test]
async fn rust_extra_lints_fire_only_when_requested() {
    let Some(b) = builder() else { return };
    let source = "pub fn first(v: &[i32]) -> i32 {\n    *v.first().unwrap()\n}\n";
    let tests = "#[test]\nfn t() { assert_eq!(exercise::first(&[4]), 4); }\n";
    let plain = build(&b, req(Language::Rust, source, tests)).await;
    assert_clean(&plain);
    let mut strict = req(Language::Rust, source, tests);
    strict.lints = vec!["clippy::unwrap_used".into()];
    let strict = build(&b, strict).await;
    let d = strict.diagnostics.iter().find(|d| d.code.as_deref() == Some("clippy::unwrap_used")).expect("lint");
    assert_eq!((d.severity, d.file, d.line), (Severity::Warning, DiagnosticFile::Source, 2));
    assert!(strict.wasm.is_some());

    let mut bad = req(Language::Rust, source, tests);
    bad.lints = vec!["-Dwarnings".into()];
    let bad = build(&b, bad).await;
    assert_eq!(errors(&bad)[0].file, DiagnosticFile::Tests);
}

#[tokio::test]
async fn rust_test_file_errors_are_attributed_to_the_tests() {
    let Some(b) = builder() else { return };
    let tests = "use exercise::*;\n\n#[test]\nfn adds() {\n    assert_eq!(subtract(2, 3), 5);\n}\n";
    let out = build(&b, req(Language::Rust, RUST_ADD, tests)).await;
    assert!(out.wasm.is_none());
    let e = errors(&out);
    assert!(!e.is_empty() && e.iter().all(|d| d.file == DiagnosticFile::Tests), "{e:#?}");
    assert_eq!(e[0].line, 5);
    assert!(e[0].rendered.contains("tests/tests.rs:5"), "{}", e[0].rendered);
}

const RUST_AXUM: &str = r#"use axum::extract::Path;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not found")]
    NotFound,
}

#[derive(Serialize)]
pub struct Greeting {
    pub message: String,
}

pub async fn greet(Path(name): Path<String>) -> Json<Greeting> {
    Json(Greeting { message: format!("hello, {name}") })
}

pub fn app() -> Router {
    Router::new().route("/hello/{name}", get(greet))
}
"#;

const RUST_AXUM_TESTS: &str = r#"use axum::body::Body;
use axum::http::{Request, StatusCode};
use exercise::*;
use http_body_util::BodyExt;
use tower::ServiceExt;

#[tokio::test]
async fn greets() {
    let response = app().oneshot(Request::get("/hello/ada").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["message"], "hello, ada");
}

#[tokio::test(start_paused = true)]
async fn time_is_virtual() {
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
}
"#;

#[tokio::test]
async fn rust_blessed_crates_resolve() {
    let Some(b) = builder() else { return };
    let out = build(&b, req(Language::Rust, RUST_AXUM, RUST_AXUM_TESTS)).await;
    assert_clean(&out);
    eprintln!("tokio+axum Rust test binary: {} bytes", out.wasm.as_ref().unwrap().len());
}

#[tokio::test]
async fn rust_crates_outside_the_blessed_set_are_a_clean_error() {
    let Some(b) = builder() else { return };
    for source in [
        "use rand::Rng;\npub fn add(a: i32, b: i32) -> i32 { a + b }\n",
        // A dependency of a blessed crate, not blessed itself.
        "extern crate pin_project_lite;\npub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    ] {
        let out = build(&b, req(Language::Rust, source, RUST_ADD_TESTS)).await;
        let e = errors(&out);
        assert!(out.wasm.is_none() && !e.is_empty(), "{source}: {:#?}", out.diagnostics);
        assert_eq!((e[0].file, e[0].line), (DiagnosticFile::Source, 1), "{e:#?}");
        assert_scrubbed(&out);
    }
}

#[tokio::test]
async fn rust_cannot_read_the_builders_own_environment() {
    let Some(b) = builder() else { return };
    // Builder::load made this process non-dumpable, so its /proc files
    // belong to root and the compiler cannot open them.
    let source = format!("pub const ENV: &[u8] = include_bytes!(\"/proc/{}/environ\");\n", std::process::id());
    let out = build(&b, req(Language::Rust, &source, RUST_ADD_TESTS)).await;
    assert!(out.wasm.is_none(), "the builder's environment was readable");
    assert_eq!(errors(&out)[0].line, 1, "{:#?}", out.diagnostics);
}

// ---------- Go ----------

const GO_ADD: &str = "package exercise\n\nfunc Add(a, b int) int {\n\treturn a + b\n}\n";
const GO_ADD_TESTS: &str = "package exercise\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tif Add(2, 3) != 5 {\n\t\tt.Fatal(\"wrong\")\n\t}\n}\n";

#[tokio::test]
async fn go_passing_build_returns_wasm() {
    let Some(b) = builder() else { return };
    let out = build(&b, req(Language::Go, GO_ADD, GO_ADD_TESTS)).await;
    assert_clean(&out);
    eprintln!("trivial Go test binary: {} bytes", out.wasm.as_ref().unwrap().len());
}

#[tokio::test]
async fn go_compile_error_points_into_the_learners_file() {
    let Some(b) = builder() else { return };
    let source = "package exercise\n\nfunc Add(a, b int) int {\n\treturn a + c\n}\n";
    let out = build(&b, req(Language::Go, source, GO_ADD_TESTS)).await;
    assert!(out.wasm.is_none());
    let e = errors(&out);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert_eq!((e[0].file, e[0].line, e[0].column), (DiagnosticFile::Source, 4, 13));
    assert_eq!(e[0].message, "undefined: c");
    assert_eq!(e[0].rendered, "exercise.go:4:13: undefined: c");
    assert_scrubbed(&out);
}

#[tokio::test]
async fn go_vet_and_staticcheck_findings_are_warnings() {
    let Some(b) = builder() else { return };
    let source = "package exercise\n\nimport \"fmt\"\n\nfunc Add(a, b int) int {\n\tfmt.Printf(\"%d\\n\", \"x\")\n\ta = a\n\treturn a + b\n}\n";
    let tests =
        "package exercise\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tt.Errorf(\"%d\", \"y\")\n}\n";
    let out = build(&b, req(Language::Go, source, tests)).await;
    assert!(out.wasm.is_some(), "warnings do not stop the build: {:#?}", out.diagnostics);
    assert!(out.diagnostics.iter().all(|d| d.severity == Severity::Warning));
    let vet: Vec<_> =
        out.diagnostics.iter().filter(|d| d.code.as_deref() == Some("vet")).map(|d| (d.file, d.line)).collect();
    assert!(vet.contains(&(DiagnosticFile::Source, 6)), "{:#?}", out.diagnostics);
    assert!(vet.contains(&(DiagnosticFile::Source, 7)), "{:#?}", out.diagnostics);
    // The test file's own problem is the author's.
    assert!(vet.contains(&(DiagnosticFile::Tests, 6)), "{:#?}", out.diagnostics);
    assert!(codes(&out).contains(&"SA4018"), "staticcheck: {:#?}", out.diagnostics);
    assert_scrubbed(&out);
}

/// staticcheck drops findings a `//lint:ignore` or `//lint:file-ignore`
/// directive names; in the learner's file each is a warning of its own.
#[tokio::test]
async fn go_lint_ignore_directives_are_reported() {
    let Some(b) = builder() else { return };
    let tests = "package exercise\n\nimport \"testing\"\n\nfunc TestF(t *testing.T) {\n\tif F() != 2 {\n\t\tt.Fatal()\n\t}\n}\n";
    let line = "package exercise\n\nfunc F() int {\n\tx := 2\n\t//lint:ignore SA4018 I know\n\tx = x\n\treturn x\n}\n";
    let file = "//lint:file-ignore SA4018 the whole file\n\npackage exercise\n\nfunc F() int {\n\tx := 2\n\tx = x\n\treturn x\n}\n";
    for (source, at, directive) in [(line, (5, 2), "//lint:ignore"), (file, (1, 1), "//lint:file-ignore")] {
        let out = build(&b, req(Language::Go, source, tests)).await;
        let d = out.diagnostics.iter().find(|d| d.code.as_deref() == Some("lint_silenced")).expect("reported");
        assert_eq!((d.severity, d.file, (d.line, d.column)), (Severity::Warning, DiagnosticFile::Source, at));
        assert_eq!(
            d.message,
            format!(
                "This exercise judges your code by its warnings: remove the `{directive}` directive, which hides staticcheck's findings."
            )
        );
        assert!(!codes(&out).contains(&"SA4018"), "staticcheck honours it: {:#?}", out.diagnostics);
        assert!(out.wasm.is_some());
    }
}

#[tokio::test]
async fn go_extra_checks_fire_only_when_requested() {
    let Some(b) = builder() else { return };
    let source = "package exercise\n\nfunc Add_Numbers(a, b int) int {\n\treturn a + b\n}\n";
    let tests = "package exercise\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tif Add_Numbers(1, 1) != 2 {\n\t\tt.Fatal(\"wrong\")\n\t}\n}\n";
    let plain = build(&b, req(Language::Go, source, tests)).await;
    assert!(!codes(&plain).contains(&"ST1003"), "{:#?}", plain.diagnostics);
    let mut strict = req(Language::Go, source, tests);
    strict.lints = vec!["ST1003".into()];
    let strict = build(&b, strict).await;
    let d = strict.diagnostics.iter().find(|d| d.code.as_deref() == Some("ST1003") && d.file == DiagnosticFile::Source);
    assert_eq!(d.map(|d| d.line), Some(3), "{:#?}", strict.diagnostics);
}

#[tokio::test]
async fn go_test_file_errors_are_attributed_to_the_tests() {
    let Some(b) = builder() else { return };
    let tests = "package exercise\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\t_ = Subtract(1, 2)\n}\n";
    let out = build(&b, req(Language::Go, GO_ADD, tests)).await;
    assert!(out.wasm.is_none());
    let e = errors(&out);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert_eq!((e[0].file, e[0].line, e[0].column), (DiagnosticFile::Tests, 6, 6));
}

#[tokio::test]
async fn go_blessed_modules_resolve() {
    let Some(b) = builder() else { return };
    let source = r#"package exercise

import (
	"context"
	"encoding/json"
	"net/http"

	"golang.org/x/sync/errgroup"
)

func Hello(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]string{"message": "hello"})
}

func Squares(ctx context.Context, xs []int) ([]int, error) {
	out := make([]int, len(xs))
	g, _ := errgroup.WithContext(ctx)
	for i, x := range xs {
		g.Go(func() error {
			out[i] = x * x
			return nil
		})
	}
	return out, g.Wait()
}
"#;
    let tests = r#"package exercise_test

import (
	"context"
	"net/http/httptest"
	"testing"

	"exercise"

	"github.com/google/go-cmp/cmp"
)

func TestHello(t *testing.T) {
	rec := httptest.NewRecorder()
	exercise.Hello(rec, httptest.NewRequest("GET", "/", nil))
	if diff := cmp.Diff("{\"message\":\"hello\"}\n", rec.Body.String()); diff != "" {
		t.Fatal(diff)
	}
}

func TestSquares(t *testing.T) {
	got, err := exercise.Squares(context.Background(), []int{1, 2, 3})
	if err != nil || !cmp.Equal(got, []int{1, 4, 9}) {
		t.Fatal(got, err)
	}
}
"#;
    let out = build(&b, req(Language::Go, source, tests)).await;
    assert_clean(&out);
    eprintln!("net/http+errgroup+go-cmp Go test binary: {} bytes", out.wasm.as_ref().unwrap().len());
}

#[tokio::test]
async fn go_modules_outside_the_blessed_set_are_a_clean_error() {
    let Some(b) = builder() else { return };
    let source = "package exercise\n\nimport \"github.com/pkg/errors\"\n\nfunc Add(a, b int) int {\n\t_ = errors.New(\"x\")\n\treturn a + b\n}\n";
    let out = build(&b, req(Language::Go, source, GO_ADD_TESTS)).await;
    let e = errors(&out);
    assert!(out.wasm.is_none() && !e.is_empty(), "{:#?}", out.diagnostics);
    assert_eq!((e[0].file, e[0].line), (DiagnosticFile::Source, 3), "{e:#?}");
    assert_scrubbed(&out);
}

// ---------- Both ----------

#[tokio::test]
async fn oversized_files_are_an_error_diagnostic() {
    let Some(b) = builder() else { return };
    let big = format!("// {}\n", "x".repeat(MAX_FILE_BYTES));
    for (language, tests) in [(Language::Rust, RUST_ADD_TESTS), (Language::Go, GO_ADD_TESTS)] {
        let out = build(&b, req(language, &big, tests)).await;
        assert!(out.wasm.is_none());
        let e = errors(&out);
        assert_eq!((e[0].file, e[0].code.as_deref()), (DiagnosticFile::Source, Some("too_large")));
        let out = build(&b, req(language, "", &big)).await;
        assert_eq!(errors(&out)[0].file, DiagnosticFile::Tests);
    }
}

/// Processes whose working directory is a job directory that has been
/// removed: what a toolchain process that outlived its job would look like.
fn orphaned_toolchain_processes() -> Vec<String> {
    let jobs = std::path::absolute(dir()).unwrap().join("jobs").to_string_lossy().into_owned();
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(cwd) = std::fs::read_link(entry.path().join("cwd")) else { continue };
        let cwd = cwd.to_string_lossy();
        if cwd.starts_with(&jobs) && cwd.ends_with("(deleted)") {
            let cmd = std::fs::read_to_string(entry.path().join("cmdline")).unwrap_or_default();
            found.push(format!("{}: {}", entry.file_name().to_string_lossy(), cmd.replace('\0', " ")));
        }
    }
    found
}

#[tokio::test]
async fn a_build_over_its_timeout_stops_and_leaves_no_process() {
    let Some(b) = builder_with(Options { slots: 2, build_timeout: Duration::from_millis(60), ..Options::default() })
    else {
        return;
    };
    for (language, source, tests) in
        [(Language::Rust, RUST_AXUM, RUST_AXUM_TESTS), (Language::Go, GO_ADD, GO_ADD_TESTS)]
    {
        let started = Instant::now();
        let out = b.build(req(language, source, tests)).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(5), "{language:?} took {:?}", started.elapsed());
        assert!(out.wasm.is_none());
        assert!(codes(&out).contains(&"build_timeout"), "{language:?}: {:#?}", out.diagnostics);
        assert_eq!(errors(&out).last().unwrap().file, DiagnosticFile::Source);
    }
    let orphans = orphaned_toolchain_processes();
    assert!(orphans.is_empty(), "toolchain processes outlived their job: {orphans:#?}");
}

#[tokio::test]
async fn several_builds_at_once() {
    let Some(b) = builder_with(Options { slots: 4, ..Options::default() }) else { return };
    let started = Instant::now();
    let jobs = (0..6).map(|i| {
        let b = b.clone();
        let r = if i % 2 == 0 {
            req(Language::Rust, &format!("// variant {i}\n{RUST_ADD}"), RUST_ADD_TESTS)
        } else {
            req(Language::Go, &format!("// variant {i}\n{GO_ADD}"), GO_ADD_TESTS)
        };
        tokio::spawn(async move { b.build(r).await })
    });
    let outs: Vec<_> = futures_join(jobs.collect()).await;
    for out in &outs {
        let out = out.as_ref().expect("build");
        assert_clean(out);
    }
    eprintln!("6 builds on 4 slots in {} ms", started.elapsed().as_millis());
    assert_eq!(b.slots(), (0, 4));
}

async fn futures_join<T>(handles: Vec<tokio::task::JoinHandle<T>>) -> Vec<T> {
    let mut out = Vec::new();
    for h in handles {
        out.push(h.await.unwrap());
    }
    out
}

#[tokio::test]
async fn busy_when_no_slot_frees_up_in_time() {
    let Some(b) = builder_with(Options { slots: 1, queue_timeout: Duration::from_millis(1), ..Options::default() })
    else {
        return;
    };
    let first = tokio::spawn({
        let b = b.clone();
        async move { b.build(req(Language::Rust, RUST_AXUM, RUST_AXUM_TESTS)).await }
    });
    // Wait until the first build holds the slot.
    while b.slots().0 == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(matches!(b.build(req(Language::Go, GO_ADD, GO_ADD_TESTS)).await, Err(ascend_builder::BuildError::Busy)));
    first.await.unwrap().unwrap();
}

#[tokio::test]
async fn output_round_trips_as_json_with_base64_wasm() {
    let Some(b) = builder() else { return };
    let out = build(&b, req(Language::Rust, RUST_ADD, RUST_ADD_TESTS)).await;
    let json = serde_json::to_value(&out).unwrap();
    assert!(json["wasm"].as_str().is_some_and(|s| s.starts_with("AGFzbQ")), "base64 of \\0asm");
    let back: BuildOutput = serde_json::from_value(json).unwrap();
    assert_eq!(back, out);
}

// ---------- What the binary embeds ----------

/// The grader shows learners what a failing test printed, panic locations
/// included, so the binary must not carry server paths.
fn assert_no_server_paths(wasm: &[u8]) {
    let dir = std::fs::canonicalize(dir()).unwrap().to_string_lossy().into_owned();
    let home = std::env::var("HOME").unwrap_or_default();
    for needle in [dir.as_str(), "/jobs/", "cargo-home", "/registry/src/", home.as_str()] {
        if needle.len() > 1 {
            assert!(!contains(wasm, needle.as_bytes()), "the wasm contains {needle}");
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn rust_binaries_carry_no_server_paths() {
    let Some(b) = builder() else { return };
    let source = format!("{RUST_AXUM}\npub fn boom() {{\n    panic!(\"boom\");\n}}\n");
    let tests = format!("{RUST_AXUM_TESTS}\n#[test]\nfn panics() {{\n    exercise::boom();\n}}\n");
    let out = build(&b, req(Language::Rust, &source, &tests)).await;
    let wasm = out.wasm.expect("wasm");
    assert_no_server_paths(&wasm);
    assert!(contains(&wasm, b"src/lib.rs"), "panic locations name the learner's file");
    assert!(contains(&wasm, b"tests/tests.rs"));
}

#[tokio::test]
async fn go_binaries_carry_no_server_paths() {
    let Some(b) = builder() else { return };
    let source = "package exercise\n\nimport \"golang.org/x/sync/errgroup\"\n\nfunc Boom() error {\n\tvar g errgroup.Group\n\tg.Go(func() error { panic(\"boom\") })\n\treturn g.Wait()\n}\n";
    let tests = "package exercise\n\nimport \"testing\"\n\nfunc TestBoom(t *testing.T) {\n\t_ = Boom()\n}\n";
    let out = build(&b, req(Language::Go, source, tests)).await;
    let wasm = out.wasm.expect("wasm");
    assert_no_server_paths(&wasm);
    assert!(contains(&wasm, b"exercise/exercise.go"), "trimmed to the module path");
}

// ---------- Disk ----------

/// A build that tries to write a file over the size limit fails with an
/// error diagnostic, not a 500 and not a truncated binary. The limit is
/// lowered to 4 MiB here; the 16 MiB sources stand in for gigabyte ones.
#[tokio::test]
async fn writing_a_file_over_the_size_limit_is_an_error_diagnostic() {
    let Some(b) = builder_with(Options { file_size_limit: 4 << 20, ..Options::default() }) else { return };
    let go_tests = "package exercise\n\nimport \"testing\"\n\nfunc TestBig(t *testing.T) {\n\tif len(Big) == 0 {\n\t\tt.Fatal()\n\t}\n}\n";
    // Go: a 16 MiB string in the package archive; the compiler sees EFBIG.
    let mut dense = String::from("package exercise\n\nconst s0 = \"0123456789abcdef\"\n");
    for i in 1..=20 {
        dense += &format!("const s{i} = s{p} + s{p}\n", p = i - 1);
    }
    dense += "\nvar Big = s20\n";
    let cases = [
        // rustc writing the rlib is killed by SIGXFSZ.
        ("rust, library", Language::Rust, "pub static BIG: [u8; 16 << 20] = [1; 16 << 20];\n".to_string(), "#[test]\nfn big() {\n    assert_eq!(exercise::BIG[7], 1);\n}\n".to_string()),
        // The same in the test crate: rustc writing the object for the link.
        ("rust, tests", Language::Rust, RUST_ADD.to_string(), "static BIG: [u8; 16 << 20] = [1; 16 << 20];\n\n#[test]\nfn big() {\n    assert_eq!(std::hint::black_box(&BIG)[7], 1);\n}\n".to_string()),
        ("go, compiler", Language::Go, dense, go_tests.to_string()),
        // Mostly zeros: small archive, 5 MB binary. The Go linker ignores the
        // write error and leaves a truncated file; its size gives it away.
        ("go, linker", Language::Go, "package exercise\n\nvar Big = [16 << 20]byte{1, 2, 3}\n".to_string(), go_tests.to_string()),
    ];
    for (name, language, source, tests) in cases {
        // Unique, so Go cannot answer from its cache.
        let source = format!("{source}\n// {name} {}\n", std::process::id());
        let out = build(&b, req(language, &source, &tests)).await;
        assert!(out.wasm.is_none(), "{name}: no binary");
        let errors: Vec<_> = out.diagnostics.iter().filter(|d| d.severity == Severity::Error).collect();
        assert_eq!(errors.len(), 1, "{name}: {errors:?}");
        assert_eq!(errors[0].code.as_deref(), Some("too_large"), "{name}: {errors:?}");
        assert_eq!(errors[0].file, DiagnosticFile::Source);
        assert!(errors[0].message.contains("4 MiB"), "{name}: {}", errors[0].message);
    }
}

// ---------- Toolchains ----------

/// CI must compile learners' code with what production does: the workspace
/// it tests against is prepared with the pinned toolchains.
#[test]
fn the_workspace_was_prepared_with_the_pinned_toolchains() {
    let pinned = |name: &str| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("toolchain").join(name);
        std::fs::read_to_string(path).unwrap().trim().to_string()
    };
    let Ok(env) = std::fs::read_to_string(dir().join("toolchains.env")) else {
        assert!(std::env::var_os("BUILDER_REQUIRED").is_none(), "no prepared workspace in {}", dir().display());
        return eprintln!("skipping: no prepared workspace");
    };
    let value = |key: &str| env.lines().find_map(|l| l.strip_prefix(&format!("{key}="))).unwrap_or("").to_string();
    let (rustc, go) = (value("RUST_VERSION"), value("GO_VERSION"));
    let matches =
        rustc.starts_with(&format!("rustc {} ", pinned("rust-version"))) && go == format!("go{}", pinned("go-version"));
    if std::env::var_os("BUILDER_REQUIRED").is_some() {
        assert!(matches, "prepared with `{rustc}` and `{go}`, not the pinned toolchains (crates/builder/toolchain)");
    } else if !matches {
        eprintln!("note: prepared with `{rustc}` and `{go}`, not the pinned toolchains");
    }
}
