//! Compiled test binaries in the grader: real `wasm32-wasip1` test binaries,
//! built at test time from `tests/fixtures/{rust,go}` with the toolchains on
//! PATH (`rustc` with the `wasm32-wasip1` target, `go`). Needs the grader
//! runtimes too (`make grader` or GRADER_DIR). Skipped when either is
//! missing unless GRADER_REQUIRED is set.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ascend_grader::{
    GradeError, Grader, MAX_PROGRAM_BYTES, Options, ProgramJob, ProgramOutcome, Stop, TestHarness, TestRun,
};

fn required() -> bool {
    std::env::var_os("GRADER_REQUIRED").is_some()
}

fn grader_with(options: Options) -> Option<Grader> {
    let dir = std::env::var("GRADER_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtimes/grader"));
    match Grader::load(&dir, options) {
        Ok(g) => Some(g),
        Err(e) if !required() => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn grader() -> Option<Grader> {
    grader_with(Options::default())
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// Runs a toolchain command that writes `out`; `None` (or a panic when
/// required) if the toolchain is missing or the build fails.
fn build(what: &str, mut command: Command, out: &Path) -> Option<Vec<u8>> {
    let started = Instant::now();
    let result = command.output();
    let problem = match result {
        Ok(o) if o.status.success() => None,
        Ok(o) => Some(format!("{what} failed: {}", String::from_utf8_lossy(&o.stderr))),
        Err(e) => Some(format!("{what} is not available: {e}")),
    };
    if let Some(problem) = problem {
        assert!(!required(), "{problem} (install the toolchain, or unset GRADER_REQUIRED)");
        eprintln!("skipping: {problem}");
        return None;
    }
    eprintln!("built {what} in {:?}", started.elapsed());
    Some(std::fs::read(out).unwrap())
}

/// The Rust fixture as a libtest binary, built once per test run.
fn rust_tests() -> Option<&'static [u8]> {
    static WASM: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    WASM.get_or_init(|| {
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("grader-fixture-rust.wasm");
        let mut c = Command::new("rustc");
        c.args(["--test", "--target", "wasm32-wasip1", "--edition", "2024", "-o"])
            .arg(&out)
            .arg(fixtures().join("rust/tests.rs"));
        build("rustc --target wasm32-wasip1", c, &out)
    })
    .as_deref()
}

/// The Go fixture as a `go test -c` binary (it imports `net/http`, so it is
/// the size a typical Go exercise's binary will be), built once per test run.
fn go_tests() -> Option<&'static [u8]> {
    static WASM: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    WASM.get_or_init(|| {
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("grader-fixture-go.wasm");
        let mut c = Command::new("go");
        c.args(["test", "-c", "-o"])
            .arg(&out)
            .arg(".")
            .current_dir(fixtures().join("go"))
            .env("GOOS", "wasip1")
            .env("GOARCH", "wasm")
            .env("GOTOOLCHAIN", "local")
            .env("GOFLAGS", "-mod=mod")
            .env("GOPROXY", "off");
        build("go test -c (GOOS=wasip1)", c, &out)
    })
    .as_deref()
}

fn job(harness: TestHarness, wasm: &[u8], tests: &[&str], time_limit_ms: u64) -> ProgramJob {
    ProgramJob {
        harness,
        wasm: wasm.to_vec(),
        tests: tests.iter().map(|t| t.to_string()).collect(),
        time_limit: Duration::from_millis(time_limit_ms),
    }
}

/// Grader, Rust binary and Go binary, or skip.
fn setup() -> Option<(Grader, &'static [u8], &'static [u8])> {
    Some((grader()?, rust_tests()?, go_tests()?))
}

fn summary(o: &ProgramOutcome) -> String {
    o.tests
        .iter()
        .enumerate()
        .map(|(i, t)| format!("#{i} passed={} stopped={:?} ms={:.0}\n{}\n", t.passed, t.stopped, t.ms, t.output))
        .collect()
}

fn passed(o: &ProgramOutcome) -> Vec<bool> {
    o.tests.iter().map(|t: &TestRun| t.passed).collect()
}

#[tokio::test]
async fn passing_and_failing_tests_are_told_apart_with_the_failure_in_the_output() {
    let Some((g, rust, go)) = setup() else { return };

    let o = g
        .run_program(job(TestHarness::Libtest, rust, &["passes", "fails_an_assertion", "panics_in_learner_code"], 2000))
        .await
        .unwrap();
    assert_eq!(o.load_error, None);
    assert_eq!(passed(&o), [true, false, false], "{}", summary(&o));
    assert!(o.tests.iter().all(|t| t.stopped.is_none()), "{}", summary(&o));
    assert!(o.tests[1].output.contains("two and two"), "{}", o.tests[1].output);
    assert!(o.tests[1].output.contains("left: 4"), "{}", o.tests[1].output);
    assert!(o.tests[2].output.contains("index out of bounds"), "{}", o.tests[2].output);

    let o = g
        .run_program(job(TestHarness::GoTest, go, &["TestPasses", "TestFailsAnAssertion", "TestPanics"], 2000))
        .await
        .unwrap();
    assert_eq!(o.load_error, None);
    assert_eq!(passed(&o), [true, false, false], "{}", summary(&o));
    assert!(o.tests.iter().all(|t| t.stopped.is_none()), "{}", summary(&o));
    assert!(o.tests[0].output.contains("learner output from a passing test"), "{}", o.tests[0].output);
    assert!(o.tests[1].output.contains("Add(2, 2) = 4, want 5"), "{}", o.tests[1].output);
    assert!(o.tests[2].output.contains("index out of range"), "{}", o.tests[2].output);
}

#[tokio::test]
async fn learner_prints_on_either_stream_do_not_hide_a_pass() {
    let Some((g, rust, _)) = setup() else { return };
    let o = g.run_program(job(TestHarness::Libtest, rust, &["prints_then_passes"], 2000)).await.unwrap();
    assert_eq!(passed(&o), [true], "{}", summary(&o));
}

#[tokio::test]
async fn an_infinite_loop_stops_at_its_limit_and_the_next_test_still_runs() {
    let Some((g, rust, go)) = setup() else { return };
    for (harness, wasm, tests) in [
        (TestHarness::Libtest, rust, ["loops_forever", "passes"]),
        (TestHarness::GoTest, go, ["TestLoopsForever", "TestPasses"]),
    ] {
        let o = g.run_program(job(harness, wasm, &tests, 300)).await.unwrap();
        assert_eq!(passed(&o), [false, true], "{harness:?}: {}", summary(&o));
        assert_eq!(o.tests[0].stopped, Some(Stop::TimeLimit), "{harness:?}");
        let ms = o.tests[0].ms;
        let per_test = o.budget.as_secs_f64() * 1000.0 / 2.0;
        assert!(ms >= 300.0 && ms < per_test + 200.0, "{harness:?}: stopped after {ms} ms (budget {per_test} ms)");
    }
}

#[tokio::test]
async fn a_test_asleep_in_the_host_is_stopped_at_its_limit_too() {
    let Some((g, rust, go)) = setup() else { return };
    // Epoch interruption only stops running code; a guest blocked in
    // `poll_oneoff` is stopped by the per-test deadline instead.
    for (harness, wasm, tests) in
        [(TestHarness::Libtest, rust, ["sleeps", "passes"]), (TestHarness::GoTest, go, ["TestSleeps", "TestPasses"])]
    {
        let started = Instant::now();
        let o = g.run_program(job(harness, wasm, &tests, 300)).await.unwrap();
        assert_eq!(passed(&o), [false, true], "{harness:?}: {}", summary(&o));
        assert_eq!(o.tests[0].stopped, Some(Stop::TimeLimit), "{harness:?}");
        assert!(started.elapsed() < Duration::from_secs(10), "{harness:?}: {:?}", started.elapsed());
    }
}

#[tokio::test]
async fn runaway_recursion_and_memory_hogs_are_contained() {
    let Some((_, rust, go)) = setup() else { return };
    let Some(g) = grader_with(Options { memory_limit: 64 << 20, ..Options::default() }) else { return };
    for (harness, wasm, tests) in [
        (TestHarness::Libtest, rust, ["recurses_forever", "hogs_memory", "passes"]),
        (TestHarness::GoTest, go, ["TestRecursesForever", "TestHogsMemory", "TestPasses"]),
    ] {
        let o = g.run_program(job(harness, wasm, &tests, 2000)).await.unwrap();
        assert_eq!(passed(&o), [false, false, true], "{harness:?}: {}", summary(&o));
        assert!(o.elapsed < o.budget + Duration::from_secs(5), "{harness:?}: {:?}", o.elapsed);
        eprintln!("{harness:?}:\n{}", summary(&o));
    }
}

#[tokio::test]
async fn a_name_that_matches_no_test_or_only_a_prefix_does_not_pass() {
    let Some((g, rust, go)) = setup() else { return };
    let o = g
        .run_program(job(TestHarness::Libtest, rust, &["no_such_test", "passe", "passes", "passes_longer_name"], 2000))
        .await
        .unwrap();
    assert_eq!(passed(&o), [false, false, true, true], "{}", summary(&o));
    // `--exact`: `passes` runs that test only, not every name it prefixes.
    assert!(!o.tests[2].output.contains("passes_longer_name"), "{}", o.tests[2].output);

    let o = g
        .run_program(job(TestHarness::GoTest, go, &["TestNoSuch", "TestPass", "TestPasses", "TestPassesLonger"], 2000))
        .await
        .unwrap();
    assert_eq!(passed(&o), [false, false, true, true], "{}", summary(&o));
    assert!(!o.tests[2].output.contains("TestPassesLonger"), "{}", o.tests[2].output);
}

#[tokio::test]
async fn exiting_early_does_not_pass() {
    let Some((g, rust, go)) = setup() else { return };
    let o = g.run_program(job(TestHarness::Libtest, rust, &["exits_early"], 2000)).await.unwrap();
    assert_eq!(passed(&o), [false], "{}", summary(&o));
    // `go test`'s own -test.paniconexit0 turns os.Exit(0) in a test into a
    // panic, so even the forged line below does not pass in Go.
    let o = g.run_program(job(TestHarness::GoTest, go, &["TestExitsEarly", "TestForgesAPass"], 2000)).await.unwrap();
    assert_eq!(passed(&o), [false, false], "{}", summary(&o));
    assert!(o.tests[0].output.contains("os.Exit(0)"), "{}", o.tests[0].output);
}

#[tokio::test]
async fn a_forged_pass_line_with_a_clean_exit_is_the_documented_limit() {
    let Some((g, rust, _)) = setup() else { return };
    // Code inside the binary can print anything and exit 0, so a deliberate
    // forgery of libtest's line passes. The rule only guarantees that
    // accidents (an early exit, a crash, a filter that matches nothing) never
    // do. This test pins the limit down; if it starts failing, the grader
    // got stricter and the docs should say so.
    let o = g.run_program(job(TestHarness::Libtest, rust, &["forges_a_pass"], 2000)).await.unwrap();
    assert_eq!(passed(&o), [true], "{}", summary(&o));
}

#[tokio::test]
async fn state_from_one_test_does_not_leak_into_the_next() {
    let Some((g, rust, go)) = setup() else { return };
    let o = g.run_program(job(TestHarness::Libtest, rust, &["global_a", "global_b"], 2000)).await.unwrap();
    assert_eq!(passed(&o), [true, true], "{}", summary(&o));
    let o = g.run_program(job(TestHarness::GoTest, go, &["TestGlobalA", "TestGlobalB"], 2000)).await.unwrap();
    assert_eq!(passed(&o), [true, true], "{}", summary(&o));
}

/// Unlike the interpreters (Python gets a read-only `/lib`), a test binary
/// gets no preopened directory at all, so no path reaches the host: reads,
/// listings and writes, absolute or relative, all fail inside the guest.
#[tokio::test]
async fn test_binaries_see_no_files_at_all() {
    let Some((g, rust, go)) = setup() else { return };
    for (harness, wasm, test) in
        [(TestHarness::Libtest, rust, "sees_no_files"), (TestHarness::GoTest, go, "TestSeesNoFiles")]
    {
        let o = g.run_program(job(harness, wasm, &[test], 2000)).await.unwrap();
        assert_eq!(passed(&o), [true], "{harness:?}: {}", summary(&o));
        let lines: Vec<&str> = o.tests[0].output.lines().collect();
        assert_eq!(lines.len(), 6, "{harness:?}: one line per probe: {}", o.tests[0].output);
        assert!(lines.iter().all(|l| l.ends_with(": blocked")), "{harness:?}: {}", o.tests[0].output);
    }
}

#[tokio::test]
async fn go_deadlocks_fail_cleanly_and_goroutines_contexts_and_httptest_work() {
    let Some((g, _, go)) = setup() else { return };
    let o = g
        .run_program(job(TestHarness::GoTest, go, &["TestDeadlock", "TestGoroutines", "TestHTTP"], 2000))
        .await
        .unwrap();
    assert_eq!(passed(&o), [false, true, true], "{}", summary(&o));
    assert_eq!(o.tests[0].stopped, None);
    assert!(o.tests[0].output.contains("all goroutines are asleep"), "{}", o.tests[0].output);
}

#[tokio::test]
async fn timing_of_a_six_test_job() {
    let Some((g, rust, go)) = setup() else { return };
    // Not an assertion on speed (CI machines vary); the numbers are printed
    // for whoever tunes PROGRAM_STARTUP or the engine (`--nocapture`).
    for (harness, wasm, tests) in [
        (
            TestHarness::Libtest,
            rust,
            ["passes", "passes_longer_name", "global_a", "global_b", "fails_an_assertion", "panics_in_learner_code"],
        ),
        (
            TestHarness::GoTest,
            go,
            ["TestPasses", "TestPassesLonger", "TestGlobalA", "TestGlobalB", "TestGoroutines", "TestHTTP"],
        ),
    ] {
        let started = Instant::now();
        let o = g.run_program(job(harness, wasm, &tests, 2000)).await.unwrap();
        let ms: Vec<String> = o.tests.iter().map(|t| format!("{:.1}", t.ms)).collect();
        eprintln!(
            "{harness:?}: {} KiB module, job {:?} (outcome elapsed {:?}); per test ms: {}",
            wasm.len() >> 10,
            started.elapsed(),
            o.elapsed,
            ms.join(", ")
        );
        assert_eq!(o.tests.len(), 6);
    }
}

#[tokio::test]
async fn one_slot_covers_the_whole_job() {
    let Some((_, rust, _)) = setup() else { return };
    let Some(g) = grader_with(Options { slots: 1, queue_timeout: Duration::from_millis(50), ..Options::default() })
    else {
        return;
    };
    let slow = job(TestHarness::Libtest, rust, &["loops_forever", "loops_forever"], 300);
    let (a, b) = tokio::join!(g.run_program(slow.clone()), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        g.run_program(slow.clone()).await
    });
    assert_eq!(a.unwrap().tests.len(), 2);
    assert!(matches!(b, Err(GradeError::Busy)), "{b:?}");
}

/// A hand-assembled module: `_start` writes `stdout` with WASI's `fd_write`
/// and returns. `import` replaces the import's module and function names.
fn wasi_module(stdout: &str, import: (&str, &str)) -> Vec<u8> {
    fn section(id: u8, content: &[u8]) -> Vec<u8> {
        let mut s = vec![id, u8::try_from(content.len()).unwrap()];
        s.extend_from_slice(content);
        s
    }
    fn name(n: &str) -> Vec<u8> {
        let mut v = vec![u8::try_from(n.len()).unwrap()];
        v.extend_from_slice(n.as_bytes());
        v
    }
    let text = stdout.as_bytes();
    let mut m = b"\0asm\x01\0\0\0".to_vec();
    // Types: () -> () and (i32, i32, i32, i32) -> i32.
    m.extend(section(1, &[2, 0x60, 0, 0, 0x60, 4, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f]));
    let mut imports = vec![1];
    imports.extend(name(import.0));
    imports.extend(name(import.1));
    imports.extend([0, 1]);
    m.extend(section(2, &imports));
    m.extend(section(3, &[1, 0]));
    m.extend(section(5, &[1, 0, 1]));
    let mut exports = vec![2];
    exports.extend(name("_start"));
    exports.extend([0, 1]);
    exports.extend(name("memory"));
    exports.extend([2, 0]);
    m.extend(section(7, &exports));
    // fd_write(1, iovs = 0, 1 iovec, nwritten = 8); drop the errno.
    let body = [0, 0x41, 1, 0x41, 0, 0x41, 1, 0x41, 8, 0x10, 0, 0x1a, 0x0b];
    let mut code = vec![1, u8::try_from(body.len()).unwrap()];
    code.extend(body);
    m.extend(section(10, &code));
    // The iovec at 0 points at the text at 16.
    let mut data = vec![2, 0, 0x41, 0, 0x0b, 8, 16, 0, 0, 0];
    data.extend([u8::try_from(text.len()).unwrap(), 0, 0, 0]);
    data.extend([0, 0x41, 16, 0x0b, u8::try_from(text.len()).unwrap()]);
    data.extend(text);
    m.extend(section(11, &data));
    m
}

const FD_WRITE: (&str, &str) = ("wasi_snapshot_preview1", "fd_write");

#[tokio::test]
async fn the_pass_rule_needs_the_exact_line_and_a_clean_exit() {
    let Some(g) = grader() else { return };
    // The last column is what the learner is shown: the harness's framing for
    // the selected test is gone, anything else stays.
    let cases = [
        (TestHarness::Libtest, "running 1 test\ntest t ... ok\n", "t", true, ""),
        (TestHarness::Libtest, "test t ... ok\n", "u", false, "test t ... ok"),
        (TestHarness::Libtest, "test t ... okay\n", "t", false, "test t ... okay"),
        (TestHarness::Libtest, "running 0 tests\n", "t", false, "running 0 tests"),
        (TestHarness::GoTest, "=== RUN   TestT\n--- PASS: TestT (0.00s)\nPASS\n", "TestT", true, ""),
        (TestHarness::GoTest, "--- PASS: TestT (0.00s)\n", "TestTT", false, "--- PASS: TestT (0.00s)"),
        (
            TestHarness::GoTest,
            "testing: warning: no tests to run\nPASS\n",
            "TestT",
            false,
            "testing: warning: no tests to run",
        ),
    ];
    for (harness, stdout, name, pass, shown) in cases {
        let o = g.run_program(job(harness, &wasi_module(stdout, FD_WRITE), &[name], 1000)).await.unwrap();
        assert_eq!(o.load_error, None, "{stdout:?}");
        assert_eq!(passed(&o), [pass], "{harness:?} {stdout:?} {name}: {}", summary(&o));
        assert_eq!(o.tests[0].output, shown, "{stdout:?}");
    }
}

#[tokio::test]
async fn modules_that_are_not_acceptable_are_load_errors() {
    let Some(g) = grader() else { return };
    let mut oversized = wasi_module("", FD_WRITE);
    oversized.resize(MAX_PROGRAM_BYTES + 1, 0);
    let no_start = {
        // The same module with its export renamed.
        let m = wasi_module("", FD_WRITE);
        let at = m.windows(6).position(|w| w == b"_start").unwrap();
        let mut m = m;
        m[at..at + 6].copy_from_slice(b"_begin");
        m
    };
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("garbage", b"this is not wasm at all".to_vec(), "not a WebAssembly module"),
        ("an ELF file", b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0".to_vec(), "not a WebAssembly module"),
        ("a truncated module", wasi_module("", FD_WRITE)[..20].to_vec(), "not a valid WebAssembly module"),
        ("oversized", oversized, "the limit is 32 MiB"),
        ("a non-WASI import", wasi_module("", ("env", "fd_write")), "imports `fd_write` from `env`"),
        ("an unknown WASI name", wasi_module("", ("wasi_snapshot_preview1", "no_such_call")), "imports"),
        ("no _start", no_start, "no `_start`"),
    ];
    for (what, wasm, needle) in cases {
        let o = g.run_program(job(TestHarness::Libtest, &wasm, &["t"], 1000)).await.unwrap();
        let err = o.load_error.unwrap_or_else(|| panic!("{what} was accepted"));
        assert!(err.contains(needle), "{what}: {err}");
        assert!(o.tests.is_empty(), "{what}");
    }
}
