//! Shared pieces of turning tool output into [`Diagnostic`]s: removing
//! server paths, and the size caps.
use std::path::Path;

use crate::{Diagnostic, DiagnosticFile, MAX_DIAGNOSTICS, MAX_RENDERED_BYTES, Severity};

/// Replaces server paths in tool output: the job directory disappears (so
/// files read `src/lib.rs`, `exercise.go`), dependency sources read
/// `axum-0.8.9/src/...` or `golang.org/x/sync@v0.25.0/...`, and the
/// workspace and toolchain roots become placeholders.
#[derive(Debug, Clone, Default)]
pub(crate) struct Scrubber {
    /// (needle, replacement), longest needle first.
    pairs: Vec<(String, String)>,
    /// Directories whose children are job directories. Any job's directory
    /// is removed, not only this job's: staticcheck's cache returns findings
    /// recorded by an earlier job with the same code, paths included.
    jobs: Vec<String>,
}

impl Scrubber {
    pub fn add(&mut self, path: &Path, replacement: &str) {
        let needle = path.to_string_lossy().trim_end_matches('/').to_string();
        if needle.len() < 2 {
            return;
        }
        // `dir/` first, so `dir/x` becomes `x` when the replacement is empty.
        let with_slash = format!("{needle}/");
        let dir_replacement = if replacement.is_empty() { String::new() } else { format!("{replacement}/") };
        self.pairs.push((with_slash, dir_replacement));
        self.pairs.push((needle, if replacement.is_empty() { ".".into() } else { replacement.into() }));
        self.pairs.sort_by_key(|(needle, _)| std::cmp::Reverse(needle.len()));
    }

    pub fn add_jobs(&mut self, jobs: &Path) {
        self.jobs.push(format!("{}/", jobs.to_string_lossy().trim_end_matches('/')));
    }

    /// This scrubber plus the job directory.
    pub fn for_job(&self, job: &Path) -> Self {
        let mut scrubber = self.clone();
        scrubber.add(job, "");
        if let Ok(real) = job.canonicalize()
            && real != job
        {
            scrubber.add(&real, "");
        }
        scrubber
    }

    pub fn scrub(&self, text: &str) -> String {
        let mut text = text.to_string();
        for jobs in &self.jobs {
            text = remove_job_dirs(&text, jobs);
        }
        for (needle, replacement) in &self.pairs {
            if text.contains(needle.as_str()) {
                text = text.replace(needle.as_str(), replacement);
            }
        }
        text
    }
}

/// `{jobs}{32 hex digits}/x` becomes `x`, and a bare `{jobs}{id}` becomes `.`.
fn remove_job_dirs(text: &str, jobs: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(jobs) {
        let after = &rest[at + jobs.len()..];
        let id_len = after.bytes().take_while(u8::is_ascii_hexdigit).count();
        out.push_str(&rest[..at]);
        if id_len == 32 {
            match after[id_len..].strip_prefix('/') {
                Some(tail) => rest = tail,
                None => {
                    out.push('.');
                    rest = &after[id_len..];
                }
            }
        } else {
            out.push_str(jobs);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// At most `max` bytes, cut at a character boundary, marked when cut.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    const MARK: &str = "\n[… truncated]";
    let mut end = max.saturating_sub(MARK.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{MARK}", &text[..end])
}

pub(crate) fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// A diagnostic without a position, for things that are not the tool's own
/// findings (a timeout, an oversized file, a crash).
pub(crate) fn general(
    severity: Severity,
    file: DiagnosticFile,
    code: &str,
    message: String,
    rendered: String,
) -> Diagnostic {
    Diagnostic {
        severity,
        file,
        line: 0,
        column: 0,
        end_line: 0,
        end_column: 0,
        code: Some(code.into()),
        rendered: truncate(if rendered.is_empty() { &message } else { &rendered }, MAX_RENDERED_BYTES),
        message: first_line(&message),
    }
}

/// Applies the caps: each `rendered` at most [`MAX_RENDERED_BYTES`], and at
/// most [`MAX_DIAGNOSTICS`] in all. Errors are kept before warnings (they
/// decide whether there is a binary); order is otherwise the tools' own.
pub(crate) fn cap(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let errors = diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let mut warnings_left = MAX_DIAGNOSTICS.saturating_sub(errors);
    let mut errors_left = MAX_DIAGNOSTICS;
    diagnostics
        .into_iter()
        .filter(|d| {
            let left = if d.severity == Severity::Error { &mut errors_left } else { &mut warnings_left };
            if *left == 0 {
                return false;
            }
            *left -= 1;
            true
        })
        .map(|mut d| {
            d.rendered = truncate(&d.rendered, MAX_RENDERED_BYTES);
            d
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_job_and_workspace_paths() {
        let mut s = Scrubber::default();
        s.add(Path::new("/opt/ascend/builder/rust/cargo-home/registry/src/index.crates.io-1949cf8c6b5b557f"), "");
        s.add(Path::new("/opt/ascend/builder"), "<builder>");
        let s = s.for_job(Path::new("/opt/ascend/builder/jobs/abc"));
        assert_eq!(
            s.scrub("--> /opt/ascend/builder/jobs/abc/src/lib.rs:1:2 and /opt/ascend/builder/rust/cargo-home/registry/src/index.crates.io-1949cf8c6b5b557f/axum-0.8.9/src/lib.rs"),
            "--> src/lib.rs:1:2 and axum-0.8.9/src/lib.rs"
        );
        assert_eq!(s.scrub("in /opt/ascend/builder/go/mod"), "in <builder>/go/mod");
        assert_eq!(s.scrub("no Go files in /opt/ascend/builder/jobs/abc"), "no Go files in .");
    }

    #[test]
    fn scrubs_other_jobs_directories() {
        let mut s = Scrubber::default();
        s.add_jobs(Path::new("/w/jobs"));
        s.add(Path::new("/w"), "<builder>");
        let id = "37333d7fa04e4bf98fcb64aa136ba2ae";
        assert_eq!(s.scrub(&format!("/w/jobs/{id}/exercise.go:6:13: x and /w/jobs/{id}")), "exercise.go:6:13: x and .");
        assert_eq!(s.scrub("/w/jobs/short/x"), "<builder>/jobs/short/x");
    }

    #[test]
    fn truncates_at_a_char_boundary() {
        let text = "é".repeat(100);
        let cut = truncate(&text, 51);
        assert!(cut.len() <= 51 && cut.ends_with("[… truncated]"), "{cut}");
        assert_eq!(truncate("short", 51), "short");
    }

    #[test]
    fn caps_keep_errors_first() {
        let d =
            |severity| general(severity, DiagnosticFile::Source, "x", "m".into(), "r".repeat(MAX_RENDERED_BYTES * 2));
        let mut all: Vec<Diagnostic> = (0..150).map(|_| d(Severity::Warning)).collect();
        all.push(d(Severity::Error));
        let capped = cap(all);
        assert_eq!(capped.len(), MAX_DIAGNOSTICS);
        assert!(capped.iter().any(|d| d.severity == Severity::Error));
        assert!(capped.iter().all(|d| d.rendered.len() <= MAX_RENDERED_BYTES));
    }
}
