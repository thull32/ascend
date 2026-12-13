//! Running one toolchain step: cleared environment, own process group,
//! memory limit, capped output, and a deadline that kills the whole group.
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use rustix::process::{Pid, Resource, Rlimit, Signal, kill_process_group, prlimit};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::time::Instant;

use crate::BuildError;

/// Data (heap and other private writable mappings) per toolchain process.
/// A cold Go build of net/http peaks near 300 MB and rustc on an axum test
/// crate near 150 MB; this stops a hostile `const` or macro expansion from
/// taking the machine's memory before the deadline does.
const MEMORY_LIMIT: u64 = 2 << 30;

/// Limits that differ per builder (the file size is configurable, so tests
/// can hit it without writing gigabytes).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// The largest file a toolchain process may write (`RLIMIT_FSIZE`).
    pub file_size: u64,
}
/// Each of stdout and stderr is kept up to this size; the rest is read and dropped.
const OUTPUT_CAP: usize = 4 << 20;

/// What a step did.
pub(crate) struct Ran {
    pub status: Option<ExitStatus>,
    pub stdout: String,
    pub stderr: String,
    /// The deadline passed and the process group was killed.
    pub timed_out: bool,
    /// A process in the step tried to write a file over the size limit.
    pub file_too_large: bool,
}

impl Ran {
    pub fn success(&self) -> bool {
        self.status.is_some_and(|s| s.success())
    }

    pub fn code(&self) -> Option<i32> {
        self.status.and_then(|s| s.code())
    }
}

/// A command for `program` with nothing inherited: an empty environment
/// (callers add only what the toolchain needs), the job directory as the
/// working directory, and no stdin.
pub(crate) fn command(program: &Path, cwd: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear().current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Its own process group, so the deadline can kill everything the step
    // started (`go` runs `compile`, `link` and `vet` as children).
    cmd.process_group(0);
    cmd.kill_on_drop(true);
    cmd
}

/// Runs `cmd` until it exits or `deadline` passes. At the deadline every
/// process in the step's group is killed with SIGKILL before the step's
/// leader is reaped, so the group id cannot have been reused.
pub(crate) async fn run(mut cmd: Command, deadline: Instant, limits: Limits) -> Result<Ran, BuildError> {
    if Instant::now() >= deadline {
        let (stdout, stderr) = (String::new(), String::new());
        return Ok(Ran { status: None, stdout, stderr, timed_out: true, file_too_large: false });
    }
    let mut child = cmd.spawn().map_err(|e| BuildError::Internal(format!("starting a toolchain step: {e}")))?;
    let pid = child.id().and_then(|id| i32::try_from(id).ok()).and_then(Pid::from_raw);
    if let Some(pid) = pid {
        // Set right after the spawn; processes the step starts later inherit
        // them. No core files: they would land in the job directory.
        for (resource, value) in
            [(Resource::Data, MEMORY_LIMIT), (Resource::Fsize, limits.file_size), (Resource::Core, 0)]
        {
            let limit = Rlimit { current: Some(value), maximum: Some(value) };
            if let Err(e) = prlimit(Some(pid), resource, limit) {
                tracing::debug!(error = %e, ?resource, "could not limit a toolchain step (it may have exited)");
            }
        }
    }
    let stdout = tokio::spawn(read_capped(child.stdout.take()));
    let stderr = tokio::spawn(read_capped(child.stderr.take()));

    let (status, timed_out) = tokio::select! {
        status = child.wait() => (Some(status.map_err(|e| BuildError::Internal(format!("waiting for a toolchain step: {e}")))?), false),
        () = tokio::time::sleep_until(deadline) => {
            if let Some(pid) = pid {
                // The leader is not reaped yet, so `pid` still names this group.
                let _ = kill_process_group(pid, Signal::KILL);
            }
            let _ = child.start_kill();
            let _ = child.wait().await;
            (None, true)
        }
    };
    // Output pipes close when the last process holding them exits. Bound the
    // wait anyway, in case something outside the group inherited them.
    let grace = Duration::from_secs(2);
    let stdout = tokio::time::timeout(grace, stdout).await.ok().and_then(Result::ok).unwrap_or_default();
    let stderr = tokio::time::timeout(grace, stderr).await.ok().and_then(Result::ok).unwrap_or_default();
    let file_too_large = status.is_some_and(|s| s.signal() == Some(Signal::XFSZ.as_raw()))
        || hit_file_size_limit(&stdout)
        || hit_file_size_limit(&stderr);
    Ok(Ran { status, stdout, stderr, timed_out, file_too_large })
}

/// Whether a step's output reports the file size limit. A process the
/// signal kills shows only in its parent's message (rustc: "linking with
/// `rust-lld` failed: signal: 25 (SIGXFSZ)"); the Go tools ignore the signal
/// and see `EFBIG` ("file too large") instead. The Go linker drops that error
/// on its output file, so callers also check the size of what was written.
fn hit_file_size_limit(output: &str) -> bool {
    output.contains("SIGXFSZ") || output.to_ascii_lowercase().contains("file too large")
}

/// Reads a pipe to its end, keeping the first [`OUTPUT_CAP`] bytes.
async fn read_capped(pipe: Option<impl AsyncRead + Unpin>) -> String {
    let Some(mut pipe) = pipe else { return String::new() };
    let mut kept = Vec::new();
    let mut buf = [0u8; 16 << 10];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = OUTPUT_CAP.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}
