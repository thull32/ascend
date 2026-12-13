//! Slots, per-job directories and the deadline around the language steps.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::Semaphore;

use crate::caches::{CacheTrim, SharedCaches};
use crate::diagnostics::{cap, general};
use crate::process::Limits;
use crate::workspace::Workspace;
use crate::{
    BuildError, BuildOutput, BuildRequest, Diagnostic, DiagnosticFile, Language, MAX_FILE_BYTES, Options, Severity, go,
    rust,
};

struct Inner {
    workspace: Workspace,
    slots: Arc<Semaphore>,
    options: Options,
    caches: SharedCaches,
}

/// Builds exercises. Cheap to clone; clones share the slots.
#[derive(Clone)]
pub struct Builder {
    inner: Arc<Inner>,
}

/// What a language's steps produced.
pub(crate) struct Built {
    pub diagnostics: Vec<Diagnostic>,
    /// Present only when no step reported an error.
    pub wasm: Option<Vec<u8>>,
    pub timed_out: bool,
}

/// A job's working directory: an unguessable name, owner-only, removed when
/// the job ends however it ends.
pub(crate) struct JobDir {
    path: PathBuf,
    limits: Limits,
}

impl JobDir {
    fn create(jobs: &Path, limits: Limits) -> Result<Self, BuildError> {
        use std::os::unix::fs::DirBuilderExt;
        // 122 random bits from the OS generator.
        let path = jobs.join(uuid::Uuid::new_v4().simple().to_string());
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| BuildError::Internal(format!("creating a job directory: {e}")))?;
        let dir = Self { path, limits };
        for sub in ["home", "tmp"] {
            dir.mkdir(sub)?;
        }
        Ok(dir)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The limits for this job's toolchain processes.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn mkdir(&self, sub: &str) -> Result<PathBuf, BuildError> {
        let path = self.path.join(sub);
        std::fs::create_dir_all(&path).map_err(|e| BuildError::Internal(format!("creating {sub}: {e}")))?;
        Ok(path)
    }

    pub fn write(&self, name: &str, contents: &str) -> Result<(), BuildError> {
        std::fs::write(self.path.join(name), contents).map_err(|e| BuildError::Internal(format!("writing {name}: {e}")))
    }
}

impl Drop for JobDir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.path) {
            tracing::warn!(error = %e, "could not remove a job directory");
        }
    }
}

impl Builder {
    /// Loads the prepared workspace in `dir` (`scripts/builder-toolchains.sh`).
    ///
    /// Also marks this process non-dumpable (Linux), so its `/proc/<pid>`
    /// files (`environ`, `cmdline`, `mem`) belong to root: compile-time file
    /// reads in learner code (`include_str!("/proc/1/environ")`) cannot read
    /// the environment of the process that runs the toolchains, even when
    /// that process is the API with its secrets. The side effect is that the
    /// process cannot dump core or be attached to by a same-user debugger.
    pub fn load(dir: &Path, options: Options) -> Result<Self, BuildError> {
        let workspace = Workspace::load(dir)?;
        #[cfg(target_os = "linux")]
        if let Err(e) = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable) {
            tracing::warn!(error = %e, "could not mark the process non-dumpable");
        }
        let slots = Arc::new(Semaphore::new(options.slots.max(1)));
        let caches = SharedCaches::load(vec![workspace.go.cache.clone(), workspace.go.staticcheck_cache.clone()]);
        Ok(Self { inner: Arc::new(Inner { workspace, slots, options, caches }) })
    }

    /// Builds once a slot is free. Refuses with [`BuildError::Busy`] if none
    /// frees up within the queue timeout.
    ///
    /// The build runs in its own task, holding its slot until the toolchain
    /// is done: if the caller stops waiting, the job still runs to its end
    /// (at most the build timeout) and removes its directory, rather than
    /// leaving a compiler half-way through.
    pub async fn build(&self, req: BuildRequest) -> Result<BuildOutput, BuildError> {
        if let Some(rejected) = oversized(&req) {
            return Ok(BuildOutput { diagnostics: vec![rejected], wasm: None, elapsed_ms: 0 });
        }
        let permit = tokio::time::timeout(self.inner.options.queue_timeout, self.inner.slots.clone().acquire_owned())
            .await
            .map_err(|_| BuildError::Busy)?
            // Closed: the service is draining (see `close`).
            .map_err(|_| BuildError::Busy)?;
        let builder = self.clone();
        tokio::spawn(async move {
            let output = run_job(&builder.inner, &req).await;
            drop(permit);
            if req.language == Language::Go && builder.inner.caches.build_done() {
                tokio::spawn(async move { builder.trim_caches().await });
            }
            output
        })
        .await
        .map_err(|e| BuildError::Internal(format!("build task failed: {e}")))?
    }

    /// Removes what Go builds added to the shared Go caches since load,
    /// once no build runs (it waits for running ones and holds new ones
    /// back meanwhile, a few milliseconds). Runs by itself every 32 Go
    /// builds. `None` once the builder is closed.
    pub async fn trim_caches(&self) -> Option<CacheTrim> {
        let total = u32::try_from(self.inner.options.slots.max(1)).unwrap_or(u32::MAX);
        let all = self.inner.slots.clone().acquire_many_owned(total).await.ok()?;
        let builder = self.clone();
        let started = Instant::now();
        let trimmed = tokio::task::spawn_blocking(move || builder.inner.caches.trim()).await.ok();
        drop(all);
        if let Some(t) = trimmed {
            tracing::info!(
                entries = t.entries,
                bytes = t.bytes,
                ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "trimmed the Go caches"
            );
        }
        trimmed
    }

    /// Stops taking builds: builds waiting for a slot, and any asked for
    /// later, get [`BuildError::Busy`]; builds already running finish. For a
    /// draining service, whose remaining time covers a running build but not
    /// a wait in the queue as well.
    pub fn close(&self) {
        self.inner.slots.close();
    }

    pub fn options(&self) -> &Options {
        &self.inner.options
    }

    /// (slots in use, total slots) on this instance.
    pub fn slots(&self) -> (usize, usize) {
        let total = self.inner.options.slots.max(1);
        (total.saturating_sub(self.inner.slots.available_permits()), total)
    }
}

/// The error for a build that tried to write a file over the size limit.
pub(crate) fn file_too_large(limits: Limits) -> Diagnostic {
    let message = format!(
        "The build tried to write a file larger than {} MiB and was stopped. A very large constant, static or array can do this.",
        limits.file_size.div_ceil(1 << 20)
    );
    general(Severity::Error, DiagnosticFile::Source, "too_large", message, String::new())
}

/// The linked test binary, or an error diagnostic when it is over
/// [`MAX_WASM_BYTES`](crate::MAX_WASM_BYTES) or reached the file size limit
/// (the Go linker ignores the write error and leaves a truncated file).
pub(crate) fn read_wasm(job: &JobDir, name: &str) -> Result<Result<Vec<u8>, Diagnostic>, BuildError> {
    let path = job.path().join(name);
    let size =
        std::fs::metadata(&path).map_err(|e| BuildError::Internal(format!("reading the test binary: {e}")))?.len();
    if size >= job.limits().file_size {
        return Ok(Err(file_too_large(job.limits())));
    }
    if size > crate::MAX_WASM_BYTES as u64 {
        let message = format!(
            "The test binary is {} MiB; the limit is {} MiB. Use fewer or smaller dependencies.",
            size.div_ceil(1 << 20),
            crate::MAX_WASM_BYTES >> 20
        );
        return Ok(Err(general(Severity::Error, DiagnosticFile::Source, "too_large", message, String::new())));
    }
    std::fs::read(&path).map(Ok).map_err(|e| BuildError::Internal(format!("reading the test binary: {e}")))
}

/// A file over the size limit, as an error diagnostic on that file.
fn oversized(req: &BuildRequest) -> Option<Diagnostic> {
    let (source, tests) = match req.language {
        Language::Rust => ("src/lib.rs", "tests/tests.rs"),
        Language::Go => ("exercise.go", "exercise_test.go"),
    };
    [(DiagnosticFile::Source, source, &req.source), (DiagnosticFile::Tests, tests, &req.tests)].into_iter().find_map(
        |(file, name, text)| {
            (text.len() > MAX_FILE_BYTES).then(|| {
                let message = format!(
                    "{name} is {} KiB; files are limited to {} KiB",
                    text.len().div_ceil(1024),
                    MAX_FILE_BYTES / 1024
                );
                general(Severity::Error, file, "too_large", message, String::new())
            })
        },
    )
}

async fn run_job(inner: &Inner, req: &BuildRequest) -> Result<BuildOutput, BuildError> {
    let timeout = inner.options.build_timeout;
    let job = JobDir::create(&inner.workspace.jobs, Limits { file_size: inner.options.file_size_limit })?;
    let started = Instant::now();
    let deadline = tokio::time::Instant::now() + timeout;
    let built = match req.language {
        Language::Rust => rust::build(&inner.workspace, &job, req, deadline).await?,
        Language::Go => {
            inner.caches.keep_own_trim_off();
            go::build(&inner.workspace, &job, req, deadline).await?
        }
    };
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    drop(job);

    let mut diagnostics = built.diagnostics;
    if built.timed_out {
        let message = format!(
            "The build took longer than {} s and was stopped. Very large constants or deeply recursive macros or generics can do this.",
            timeout.as_secs_f64()
        );
        diagnostics.push(general(Severity::Error, DiagnosticFile::Source, "build_timeout", message, String::new()));
    }
    let failed = built.timed_out || diagnostics.iter().any(|d| d.severity == Severity::Error);
    let wasm = built.wasm.filter(|_| !failed);
    Ok(BuildOutput { diagnostics: cap(diagnostics), wasm, elapsed_ms })
}
