//! # ascend-builder
//!
//! Compiles a learner's Rust or Go, together with an exercise's test file,
//! into a `wasm32-wasip1` test binary, and reports what the compiler and the
//! linters said about it. The grader then runs that binary, one fresh
//! instance per test (`ascend-grader`).
//!
//! Compilers are large native programs running on untrusted source, so the
//! builder is the least trusted piece: it holds no secrets, its only product
//! is wasm bytes (which the grader validates and sandboxes like any other
//! untrusted module) and diagnostics. Each job runs in a fresh directory with
//! an unguessable name that is removed afterwards; toolchain processes get a
//! cleared environment, no network (Go's proxy is off, cargo is never run),
//! a memory limit, and a deadline after which their whole process group is
//! killed. Nothing runs learner code at compile time: Rust exercises get no
//! build scripts or proc-macro crates of their own, and Go runs neither cgo
//! nor `go generate`. What compile-time file reading remains (`include_str!`,
//! `//go:embed`) can only find what this process can read, which is why the
//! process holds nothing worth reading.
//!
//! Each job compiles only the learner's code: every blessed dependency was
//! built once, when the workspace was prepared (`scripts/builder-toolchains.sh`).
//!
//! - **Rust.** `clippy-driver` compiles the learner's `src/lib.rs` as the
//!   library crate `exercise` (edition 2024) with clippy's default lints and
//!   rustc's warnings (`-W`), producing the rlib and the diagnostics in one
//!   pass; beside it, a check-only run with the same lints forbidden finds
//!   every `allow` or `expect` the learner wrote, each reported as a
//!   `lint_silenced` warning (`silencing`). Then `rustc --test` compiles the
//!   test file against the rlib with lints capped.
//!   Both call the compiler directly with `--extern` paths recorded when the
//!   workspace was prepared, so no cargo, no lock and no registry.
//! - **Go.** `go test -c` in a module named `exercise`, `GOOS=wasip1
//!   GOARCH=wasm`, with the prepared module and build caches and the proxy
//!   off; then `go vet` and (when installed) `staticcheck` for warnings, and
//!   a `lint_silenced` warning for each staticcheck `//lint:ignore` or
//!   `//lint:file-ignore` directive in the learner's file.
//!
//! The library has no HTTP types unless feature `server` is on, which adds
//! [`service`] and the `ascend-builder` binary that serves it.
mod builder;
mod caches;
mod diagnostics;
mod go;
mod process;
mod rust;
#[cfg(feature = "server")]
pub mod service;
mod silencing;
mod workspace;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use builder::Builder;
pub use caches::CacheTrim;

/// The learner's file and the test file each at most this many bytes.
pub const MAX_FILE_BYTES: usize = 64 << 10;
/// The test binary at most this many bytes.
pub const MAX_WASM_BYTES: usize = 32 << 20;
/// At most this many diagnostics per build; the rest are dropped.
pub const MAX_DIAGNOSTICS: usize = 100;
/// Each diagnostic's `rendered` at most this many bytes.
pub const MAX_RENDERED_BYTES: usize = 8 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Rust,
    Go,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildRequest {
    pub language: Language,
    /// The learner's file, verbatim. Rust: `src/lib.rs` of a crate named
    /// `exercise` (edition 2024). Go: `exercise.go` in a module named `exercise`.
    pub source: String,
    /// The exercise's test file. Rust: an integration test of crate
    /// `exercise` (`tests/tests.rs`, so it sees only the public API).
    /// Go: `exercise_test.go` (same package or `exercise_test`).
    pub tests: String,
    /// Extra lints for the learner's file beyond the defaults.
    /// Rust: clippy/rustc lint names (`clippy::unwrap_used`). Go: staticcheck check ids.
    #[serde(default)]
    pub lints: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticFile {
    /// The learner's file.
    Source,
    /// The exercise's side: the test file, and the exercise's configuration
    /// (an invalid extra lint name, say). Never counts against the learner.
    Tests,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub file: DiagnosticFile,
    /// 1-based, in the file as submitted; 0 when the tool gave no position.
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    /// `E0382`, `clippy::needless_range_loop`, `unused_variables`, `vet`, `SA4006`, ...
    pub code: Option<String>,
    /// One line.
    pub message: String,
    /// The tool's own human rendering (rustc's excerpt with notes and help;
    /// for Go the tool's line). Server paths removed: files appear as
    /// `src/lib.rs`, `tests/tests.rs`, `exercise.go`, `exercise_test.go`.
    pub rendered: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildOutput {
    pub diagnostics: Vec<Diagnostic>,
    /// The wasm32-wasip1 test binary; `None` when there is any error diagnostic.
    /// Base64 on the wire (JSON).
    #[serde(with = "base64_opt")]
    pub wasm: Option<Vec<u8>>,
    /// Wall time of the toolchain work, in ms.
    pub elapsed_ms: u64,
}

impl BuildOutput {
    /// Whether any diagnostic is an error (then there is no binary).
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == Severity::Error)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("builder workspace not found or incomplete in {0} (run `make builder`)")]
    Missing(PathBuf),
    #[error("every build slot is busy")]
    Busy,
    #[error("builder failure: {0}")]
    Internal(String),
}

/// See [`Options::file_size_limit`].
pub const DEFAULT_FILE_SIZE_LIMIT: u64 = 128 << 20;

#[derive(Debug, Clone)]
pub struct Options {
    /// Builds at once. A Rust build keeps about one core busy, a cold Go
    /// build several for a moment.
    pub slots: usize,
    /// How long a build may wait for a slot before the request is refused.
    pub queue_timeout: Duration,
    /// The whole build, every toolchain step together. At the deadline the
    /// job's processes are killed (grandchildren included) and the build
    /// reports an error diagnostic.
    pub build_timeout: Duration,
    /// The largest file any toolchain process may write (`RLIMIT_FSIZE`):
    /// object files, archives, the test binary, cache entries. A build that
    /// hits it fails with a `too_large` error diagnostic.
    pub file_size_limit: u64,
}

impl Default for Options {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        Self {
            slots: (cores / 2).clamp(1, 4),
            queue_timeout: Duration::from_secs(20),
            build_timeout: Duration::from_secs(30),
            file_size_limit: DEFAULT_FILE_SIZE_LIMIT,
        }
    }
}

/// `Option<Vec<u8>>` as a base64 string (or `null`) on the wire.
mod base64_opt {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => s.serialize_str(&STANDARD.encode(b)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        match Option::<String>::deserialize(d)? {
            Some(text) => STANDARD.decode(text).map(Some).map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}
