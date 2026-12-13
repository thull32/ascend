//! # ascend-grader
//!
//! Runs learner code on the server, so a recorded result ("solved") is one
//! the server computed rather than one the browser reported.
//!
//! Learner code is untrusted, so it runs inside WebAssembly: CPython and
//! QuickJS compiled to WASI, executed by Wasmtime. The sandbox gets no
//! network, no environment variables, no clock beyond reading one, and no
//! files except (for Python) a read-only standard library. CPU time is
//! bounded by epoch interruption, memory by a store limit, and concurrency by
//! a semaphore, so a hostile submission costs at most one slot for its time
//! budget.
//!
//! The harnesses (`harness/harness.py`, `harness/runner.js`, shared with the
//! browser's runners) run the learner's function on each case's arguments and
//! report what it returned. They never see expected values: the host compares
//! afterwards, running the one definition of the rule (`harness/compare.js`,
//! also the browser's) in a fresh QuickJS instance. Code that tampers with
//! the harness from inside the sandbox can therefore only report return
//! values of its choosing, which it could do anyway by returning them.
//!
//! The runtimes live in a directory laid out as
//! `python.wasm`, `lib/python3.x/…` and `qjs.wasm`; `scripts/grader-runtimes.sh`
//! downloads pinned builds and `ascend-api --prepare-grader` precompiles the
//! standard library.
//!
//! ## Compiled test binaries (Rust, Go)
//!
//! [`Grader::run_program`] runs a `wasm32-wasip1` test binary built elsewhere
//! (libtest from `rustc --test`, or `go test -c`) from the learner's code and
//! the exercise's test file. The binary is learner code, so the module is
//! untrusted: it is size-capped, compiled here (by Winch, Wasmtime's baseline
//! compiler, because it is compiled on every submission; see
//! `program::engine`), never loaded as precompiled code, and refused unless
//! it imports only WASI preview 1. Each named test runs in a fresh instance
//! with the same isolation and limits as above, per test, and passes only if
//! the binary exits cleanly *and* its harness printed that test's own pass
//! line. Anything that goes wrong by accident (a crash, an early exit, a name
//! that matches no test) therefore fails. What it cannot stop is deliberate:
//! code in the binary can print a pass line and exit 0 itself. The verdict is
//! the test framework's, run where the learner's code runs, so unlike the
//! function path above it is only as trustworthy as that code is honest.
mod program;
mod sandbox;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use program::MAX_PROGRAM_BYTES;
pub use sandbox::{Grader, precompile_stdlib};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Python,
    /// Also TypeScript, which the browser strips to JavaScript.
    JavaScript,
}

/// What one case must return. Used only on the host side: expected values
/// never enter the learner's sandbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Expected {
    pub value: Value,
    pub any_order: bool,
}

/// One grading run: the learner's code, the name the tests call, each
/// case's arguments, and what each case must return.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub language: Language,
    pub code: String,
    pub entry: String,
    pub cases: Vec<Vec<Value>>,
    pub expected: Vec<Expected>,
    /// Per case, as in the browser; the run's budget is this times the
    /// number of cases, plus the interpreter's start-up allowance.
    #[serde(with = "millis")]
    pub time_limit: Duration,
}

/// What the learner's code did with one case.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseRun {
    pub actual: Value,
    pub error: Option<String>,
    pub ms: f64,
}

/// Why a run ended before every case reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "detail")]
pub enum Stop {
    TimeLimit,
    StackOverflow,
    /// The interpreter exited or crashed; the detail is its last output.
    Crashed(String),
}

impl Stop {
    /// What to tell the learner about a case the run never reached.
    pub fn message(&self, budget: Duration) -> String {
        match self {
            Stop::TimeLimit => format!(
                "Time limit exceeded ({:.1} s for all tests). Check for an infinite loop or a slower-than-expected algorithm.",
                budget.as_secs_f64()
            ),
            Stop::StackOverflow => "Stack overflow: recursion too deep.".into(),
            Stop::Crashed(detail) if detail.is_empty() => "The program exited before the tests finished.".into(),
            Stop::Crashed(detail) => format!("The program exited before the tests finished: {detail}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Outcome {
    /// The code did not load (syntax error, missing entry point, …).
    pub compile_error: Option<String>,
    /// One entry per case, in order; `None` for cases the run never reached.
    pub cases: Vec<Option<CaseRun>>,
    /// Whether each case returned its expected value without an error,
    /// decided by the shared rule (`harness/compare.js`).
    pub passed: Vec<bool>,
    pub stopped: Option<Stop>,
    /// The time budget the run had.
    #[serde(with = "millis")]
    pub budget: Duration,
    #[serde(with = "millis")]
    pub elapsed: Duration,
}

/// The test framework a compiled test binary was built with, which decides
/// how one test is selected and how its pass is recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestHarness {
    /// Rust's libtest (`rustc --test`, `cargo test --no-run`).
    Libtest,
    /// Go's `testing` package (`go test -c`).
    GoTest,
}

/// One run of a compiled test binary: every named test, each in a fresh
/// instance of the same module.
#[derive(Clone, Serialize, Deserialize)]
pub struct ProgramJob {
    pub harness: TestHarness,
    /// A `wasm32-wasip1` test binary. Untrusted: it is validated and compiled
    /// here, never loaded as precompiled code. Base64 on the wire.
    #[serde(with = "base64_bytes")]
    pub wasm: Vec<u8>,
    /// Test names; each runs in its own fresh instance, in order.
    pub tests: Vec<String>,
    /// Per test, plus a start-up allowance for the language runtime.
    #[serde(with = "millis")]
    pub time_limit: Duration,
}

impl ProgramJob {
    /// The tests' combined time budget: each test's limit plus the language
    /// runtime's start-up allowance. Compiling the module comes on top.
    pub fn budget(&self) -> Duration {
        let tests = u32::try_from(self.tests.len()).unwrap_or(u32::MAX);
        (self.time_limit + program::STARTUP_ALLOWANCE).saturating_mul(tests)
    }
}

impl std::fmt::Debug for ProgramJob {
    // The module is megabytes of bytes nobody wants in a log line.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgramJob")
            .field("harness", &self.harness)
            .field("wasm", &format_args!("<{} bytes>", self.wasm.len()))
            .field("tests", &self.tests)
            .field("time_limit", &self.time_limit)
            .finish()
    }
}

/// What one test did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestRun {
    /// The binary exited cleanly and its harness reported this exact test as
    /// passed.
    pub passed: bool,
    /// What the learner is shown: the test's stdout and stderr interleaved,
    /// without the harness's framing (libtest's `running 1 test` and report
    /// line, Go's `=== RUN` and `--- PASS`/`FAIL` lines for this test): the
    /// learner's own prints, the panic message, `t.Errorf` lines. At most
    /// 8 KiB: all of it, or its start and its end.
    pub output: String,
    pub ms: f64,
    /// Why the test was stopped, if the sandbox stopped it (time, stack) or
    /// it crashed in a way that is not the program ending itself. A failed
    /// assertion is not a stop: libtest on `wasm32-wasip1` aborts the process
    /// and Go exits non-zero, and `output` says why.
    pub stopped: Option<Stop>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramOutcome {
    /// The module was rejected (not wasm, too large, missing `_start`, imports
    /// outside WASI preview 1): no test ran.
    pub load_error: Option<String>,
    /// One per test name, in order; empty when the module was rejected.
    pub tests: Vec<TestRun>,
    /// The tests' combined time budget (each test's limit plus start-up
    /// allowance); compiling the module is not counted.
    #[serde(with = "millis")]
    pub budget: Duration,
    /// Wall time for the whole job, compile included.
    #[serde(with = "millis")]
    pub elapsed: Duration,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Runs at once. Each holds a core for up to its budget.
    pub slots: usize,
    /// How long a run may wait for a slot before the request is refused.
    pub queue_timeout: Duration,
    /// Linear memory per run.
    pub memory_limit: usize,
}

impl Default for Options {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        Self { slots: (cores / 2).clamp(1, 4), queue_timeout: Duration::from_secs(20), memory_limit: 256 << 20 }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GradeError {
    #[error("grader runtimes not found in {0} (run `make grader`)")]
    Missing(PathBuf),
    #[error("every grading slot is busy")]
    Busy,
    #[error("grader failure: {0}")]
    Internal(String),
}

/// Durations as integer milliseconds on the wire (the grading service).
mod millis {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
        Ok(Duration::from_millis(u64::deserialize(d)?))
    }
}

/// Bytes as standard base64 on the wire: a JSON array of numbers would be
/// about four times the module's size.
mod base64_bytes {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        // Decodes from the borrowed text where the format allows, rather
        // than copying tens of megabytes into a String first.
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("base64 text")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Vec<u8>, E> {
                STANDARD.decode(v).map_err(E::custom)
            }
        }
        d.deserialize_str(Visitor)
    }
}

#[cfg(test)]
mod wire_tests {
    use std::time::Duration;

    use super::{ProgramJob, TestHarness};

    #[test]
    fn a_program_job_carries_its_module_as_base64_and_its_limit_in_millis() {
        let job = ProgramJob {
            harness: TestHarness::GoTest,
            wasm: b"\0asm\x01\0\0\0".to_vec(),
            tests: vec!["TestA".into()],
            time_limit: Duration::from_millis(1500),
        };
        let wire = serde_json::to_value(&job).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"harness": "gotest", "wasm": "AGFzbQEAAAA=", "tests": ["TestA"], "time_limit": 1500})
        );
        let back: ProgramJob = serde_json::from_value(wire).unwrap();
        assert_eq!(back.wasm, job.wasm);
        assert!(format!("{back:?}").contains("<8 bytes>"));
        let bad = serde_json::json!({"harness": "libtest", "wasm": "not base64!", "tests": [], "time_limit": 1});
        assert!(serde_json::from_value::<ProgramJob>(bad).is_err());
    }
}
