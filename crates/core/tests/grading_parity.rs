//! Every reference solution passes every test when the server grades it:
//! the Python and JavaScript solution for each lesson exercise
//! (solutions/exercises) and each practice problem (the Python in its
//! `## Solution`, plus solutions/problems/*.js). Same harness, time limits
//! and comparison rule as learners' submissions. Needs the grader runtimes;
//! see `crates/grader/tests`. `REQUIRE_ALL_SOLUTIONS=1` (CI) also fails on
//! a target with no solution.
//!
//! Rust and Go exercises (solutions/exercises/*/*.rs, *.go) also need the
//! builder workspace (`BUILDER_DIR`, default runtimes/builder; `make
//! builder`), and their starters must fail. Without the workspace they are
//! skipped, unless `BUILDER_REQUIRED` is set (CI).
use std::path::{Path, PathBuf};
use std::time::Duration;

use ascend_builder::Builder;
use ascend_core::content::{ContentSource, load_curriculum};
use ascend_core::services::reference::{Scope, check};
use ascend_grader::{Grader, Options};

#[tokio::test(flavor = "multi_thread")]
async fn every_reference_solution_passes_on_the_server() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::var("GRADER_DIR").map(PathBuf::from).unwrap_or_else(|_| root.join("runtimes/grader"));
    let slots = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let options = Options { slots, queue_timeout: Duration::from_secs(3600), ..Options::default() };
    let grader = match Grader::load(&dir, options) {
        Ok(g) => g,
        Err(e) if std::env::var_os("GRADER_REQUIRED").is_none() => return eprintln!("skipping: {e}"),
        Err(e) => panic!("{e}"),
    };
    let builder_dir = std::env::var("BUILDER_DIR").map(PathBuf::from).unwrap_or_else(|_| root.join("runtimes/builder"));
    let builder_options =
        ascend_builder::Options { slots, queue_timeout: Duration::from_secs(3600), ..Default::default() };
    let builder = match Builder::load(&builder_dir, builder_options) {
        Ok(b) => Some(b),
        Err(e) if std::env::var_os("BUILDER_REQUIRED").is_none() => {
            eprintln!("skipping Rust and Go exercises: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    };
    let curriculum = load_curriculum(&ContentSource::Disk(root.join("content"))).expect("content loads");
    let report = check(&curriculum, &grader, builder.as_ref(), &root.join("solutions"), None, Scope::All, slots).await;
    assert!(report.graded > 1000, "only {} targets found", report.graded);

    let require_all = std::env::var_os("REQUIRE_ALL_SOLUTIONS").is_some();
    let problems: Vec<String> = report
        .findings
        .iter()
        .filter(|f| require_all || !f.is_missing())
        .map(|f| {
            if f.is_missing() {
                format!("MISSING {} [{}]", f.target, f.language)
            } else {
                format!("FAIL {} [{}]: {}", f.target, f.language, f.failures.join("; "))
            }
        })
        .collect();
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

/// Program exercises go through the submission path: the API fixtures' Rust
/// and Go exercises pass with their solutions, and a solution that is the
/// starter (or one that only trips a check) is reported with its reasons.
#[tokio::test(flavor = "multi_thread")]
async fn program_reference_solutions_are_graded_and_starters_must_fail() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let grader_dir = std::env::var("GRADER_DIR").map(PathBuf::from).unwrap_or_else(|_| root.join("runtimes/grader"));
    let builder_dir = std::env::var("BUILDER_DIR").map(PathBuf::from).unwrap_or_else(|_| root.join("runtimes/builder"));
    let (grader, builder) =
        match (Grader::load(&grader_dir, Options::default()), Builder::load(&builder_dir, Default::default())) {
            (Ok(g), Ok(b)) => (g, b),
            (g, b)
                if std::env::var_os("GRADER_REQUIRED").is_none() || std::env::var_os("BUILDER_REQUIRED").is_none() =>
            {
                return eprintln!("skipping: grader {:?}, builder {:?}", g.err(), b.err());
            }
            (g, b) => panic!("grader {:?}, builder {:?}", g.err(), b.err()),
        };
    let fixtures = root.join("crates/api/tests/fixtures");
    let curriculum = load_curriculum(&ContentSource::Disk(fixtures.join("content"))).expect("fixtures load");
    let lesson = Some("lang/syntax/loops");
    let report =
        check(&curriculum, &grader, Some(&builder), &fixtures.join("solutions"), lesson, Scope::Exercises, 2).await;
    assert_eq!((report.graded, report.skipped), (2, 0));
    assert!(report.findings.is_empty(), "{:?}", report.findings);

    // Without a builder they are skipped, not passed.
    let report = check(&curriculum, &grader, None, &fixtures.join("solutions"), lesson, Scope::Exercises, 2).await;
    assert_eq!((report.graded, report.skipped), (0, 2));

    // Bad solutions, in a scratch directory.
    let dir = std::env::temp_dir().join(format!("ascend-solutions-{}", std::process::id()));
    let loops = dir.join("exercises/lang/syntax/loops");
    std::fs::create_dir_all(&loops).unwrap();
    std::fs::write(
        loops.join("rust-add.rs"),
        "pub fn add(a: i32, b: i32) -> i32 {\n    let unused = 0;\n    a.wrapping_add(b)\n}\n",
    )
    .unwrap();
    std::fs::write(loops.join("go-add.go"), "package exercise\n\nfunc Add(a, b int) int {\n\treturn a - b\n}\n")
        .unwrap();
    let report = check(&curriculum, &grader, Some(&builder), &dir, lesson, Scope::Exercises, 2).await;
    std::fs::remove_dir_all(&dir).ok();
    let failures = |language: &str| report.findings.iter().find(|f| f.language == language).map(|f| f.failures.clone());
    let go = failures("go").expect("go fails");
    assert!(
        go.iter().any(|f| f == "test TestAddsSmallNumbers failed: exercise_test.go:8: Add(1, 2) = -1, want 3"),
        "{go:?}"
    );
    let rust = failures("rust").expect("rust fails");
    assert!(rust.iter().any(|f| f.starts_with("warning src/lib.rs:2: unused_variables")), "{rust:?}");
    assert!(rust.iter().any(|f| f.starts_with("forbid: Line 3: Use the `+` operator")), "{rust:?}");
    assert!(!rust.iter().any(|f| f.starts_with("test ")), "the tests pass: {rust:?}");
}
