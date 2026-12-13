//! What Go exercises may rely on for HTTP tests, through the path a
//! submission takes (builder, then `Grader::run_program`, one fresh instance
//! per test): on `GOOS=wasip1` the `net` package is an in-process fake
//! network (`net/net_fake.go`), so `httptest.NewServer` and a real
//! `http.Client` work, deadlines included, and nothing outside the process
//! is reachable. `content/LANGUAGE_GUIDE.md` tells authors so; a toolchain
//! bump that changes it fails here.
//!
//! Needs the grader runtimes (`make grader`) and the builder workspace
//! (`make builder`); skipped without them unless `GRADER_REQUIRED` and
//! `BUILDER_REQUIRED` are set (CI).
use std::path::PathBuf;
use std::time::Duration;

use ascend_builder::{BuildRequest, Builder, Language};
use ascend_grader::{Grader, ProgramJob, TestHarness};

const SOURCE: &str = r#"package exercise

import (
	"fmt"
	"net/http"
	"time"
)

// Hello greets whoever the query names.
func Hello(w http.ResponseWriter, r *http.Request) {
	fmt.Fprintf(w, "hello %s", r.URL.Query().Get("name"))
}

// Slow answers after d, or gives up when the request is cancelled.
func Slow(d time.Duration) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-time.After(d):
			fmt.Fprint(w, "late")
		case <-r.Context().Done():
		}
	}
}
"#;

const TESTS: &str = r#"package exercise

import (
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"testing"
	"testing/synctest"
	"time"
)

func TestNewServer(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(Hello))
	defer srv.Close()
	resp, err := http.Get(srv.URL + "?name=gopher")
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	body, err := io.ReadAll(resp.Body)
	if err != nil || string(body) != "hello gopher" {
		t.Fatalf("got %q, %v", body, err)
	}
}

func TestClientTimeoutInSynctest(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		srv := httptest.NewServer(Slow(time.Hour))
		defer srv.Close()
		start := time.Now()
		_, err := (&http.Client{Timeout: 2 * time.Second}).Get(srv.URL)
		var ne net.Error
		if !errors.As(err, &ne) || !ne.Timeout() {
			t.Fatalf("want a timeout, got %v", err)
		}
		if elapsed := time.Since(start); elapsed != 2*time.Second {
			t.Fatalf("timed out after %v of simulated time", elapsed)
		}
	})
}

func TestOutsideIsUnreachable(t *testing.T) {
	if _, err := http.Get("http://example.com"); err == nil {
		t.Fatal("reached example.com")
	}
	if _, err := net.Dial("tcp", "93.184.215.14:80"); err == nil {
		t.Fatal("reached 93.184.215.14")
	}
}
"#;

#[tokio::test(flavor = "multi_thread")]
async fn go_http_tests_use_a_real_client_against_httptest_servers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let grader_dir = std::env::var("GRADER_DIR").map(PathBuf::from).unwrap_or_else(|_| root.join("runtimes/grader"));
    let grader = match Grader::load(&grader_dir, ascend_grader::Options::default()) {
        Ok(g) => g,
        Err(e) if std::env::var_os("GRADER_REQUIRED").is_none() => return eprintln!("skipping: {e}"),
        Err(e) => panic!("{e}"),
    };
    let builder_dir = std::env::var("BUILDER_DIR").map(PathBuf::from).unwrap_or_else(|_| root.join("runtimes/builder"));
    let builder = match Builder::load(&builder_dir, ascend_builder::Options::default()) {
        Ok(b) => b,
        Err(e) if std::env::var_os("BUILDER_REQUIRED").is_none() => return eprintln!("skipping: {e}"),
        Err(e) => panic!("{e}"),
    };
    let request = BuildRequest { language: Language::Go, source: SOURCE.into(), tests: TESTS.into(), lints: vec![] };
    let built = builder.build(request).await.unwrap();
    assert!(built.diagnostics.is_empty(), "go vet and staticcheck have nothing to say: {:#?}", built.diagnostics);
    let wasm = built.wasm.expect("a test binary");
    let tests = ["TestNewServer", "TestClientTimeoutInSynctest", "TestOutsideIsUnreachable"];
    let job = ProgramJob {
        harness: TestHarness::GoTest,
        wasm,
        tests: tests.iter().map(|t| t.to_string()).collect(),
        time_limit: Duration::from_secs(3),
    };
    let outcome = grader.run_program(job).await.unwrap();
    assert_eq!(outcome.load_error, None);
    for (name, run) in tests.iter().zip(&outcome.tests) {
        assert!(run.passed, "{name}: {}", run.output);
        assert!(run.stopped.is_none(), "{name}: {:?}", run.stopped);
    }
}
