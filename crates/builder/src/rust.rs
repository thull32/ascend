//! Rust: the learner's crate through clippy, then the tests through rustc.
use std::path::Path;

use serde::Deserialize;
use tokio::process::Command;
use tokio::time::Instant;

use crate::builder::{Built, JobDir, file_too_large, read_wasm};
use crate::diagnostics::{Scrubber, first_line, general};
use crate::process::{Ran, command, run};
use crate::workspace::{RustToolchain, Workspace};
use crate::{BuildError, BuildRequest, Diagnostic, DiagnosticFile, Severity, silencing};

const SOURCE: &str = "src/lib.rs";
const TESTS: &str = "tests/tests.rs";

/// The learner's lints, on top of rustc's warn-by-default ones, with `-W`:
/// `allow`s inside a dependency's macro expansion (`tokio::select!` binds a
/// pattern twice under its own `#[allow(unused_variables)]`) keep working, as
/// in any real project. The learner's own `allow` and `expect` attributes are
/// reported instead (`crate::silencing`), so they fail the lint check rather
/// than switch lints off. Clippy's deny-by-default `correctness` lints become
/// warnings, which fail the exercise just the same and still let the tests
/// run; a learner may raise any lint to an error.
const DEFAULT_LINTS: [&str; 3] = ["clippy::all", "unused", "nonstandard_style"];

pub(crate) async fn build(
    workspace: &Workspace,
    job: &JobDir,
    req: &BuildRequest,
    deadline: Instant,
) -> Result<Built, BuildError> {
    let toolchain = &workspace.rust;
    let scrub = workspace.scrub.for_job(job.path());
    if let Some(invalid) = req.lints.iter().find(|l| !valid_lint(l)) {
        let message = format!("`{invalid}` is not a Rust lint name (expected one like `clippy::unwrap_used`)");
        let diagnostic = general(Severity::Error, DiagnosticFile::Tests, "invalid_lint", message, String::new());
        return Ok(Built { diagnostics: vec![diagnostic], wasm: None, timed_out: false });
    }
    job.mkdir("src")?;
    job.mkdir("tests")?;
    job.mkdir("out")?;
    job.mkdir("out/silencing")?;
    job.write(SOURCE, &req.source)?;
    job.write(TESTS, &req.tests)?;

    // Step 1: the learner's crate, linted, to an rlib. Beside it, a
    // check-only run with the same lints forbidden, whose conflicts locate
    // every `allow` and `expect` the learner wrote (crate::silencing).
    let lints = || DEFAULT_LINTS.iter().copied().chain(req.lints.iter().map(String::as_str));
    let mut lib = compiler(&toolchain.clippy_driver, toolchain, job);
    lib.args(["--crate-name", "exercise", "--crate-type", "lib", "--out-dir", "out"]);
    for lint in lints() {
        lib.args(["-W", lint]);
    }
    lib.arg(SOURCE);
    let mut detect = compiler(&toolchain.clippy_driver, toolchain, job);
    detect.args(["--crate-name", "exercise", "--crate-type", "lib", "--emit=metadata", "--out-dir", "out/silencing"]);
    detect.args(["-F", "warnings"]);
    for lint in lints() {
        detect.args(["-F", lint]);
    }
    detect.arg(SOURCE);
    let (ran, detected) = tokio::join!(run(lib, deadline, job.limits()), run(detect, deadline, job.limits()));
    let (ran, detected) = (ran?, detected?);
    if ran.file_too_large || detected.file_too_large {
        return Ok(Built { diagnostics: vec![file_too_large(job.limits())], wasm: None, timed_out: false });
    }
    let mut diagnostics = step_diagnostics(&ran, DiagnosticFile::Source, SOURCE, &scrub);
    diagnostics.extend(silencing::rust(&detected.stderr, SOURCE, &req.source));
    let ran = Ran { timed_out: ran.timed_out || detected.timed_out, ..ran };
    if ran.timed_out || diagnostics.iter().any(|d| d.severity == Severity::Error) {
        return Ok(Built { diagnostics, wasm: None, timed_out: ran.timed_out });
    }

    // Step 2: the tests against it, lints capped (they are the author's).
    let mut tests = compiler(&toolchain.rustc, toolchain, job);
    tests.args(["--test", "--crate-name", "tests", "--cap-lints", "allow", "-C", "strip=symbols"]);
    tests.arg("--extern").arg(format!("exercise={}", job.path().join("out/libexercise.rlib").display()));
    tests.args(["-o", "out/tests.wasm", TESTS]);
    let ran = run(tests, deadline, job.limits()).await?;
    if ran.file_too_large {
        diagnostics.push(file_too_large(job.limits()));
        return Ok(Built { diagnostics, wasm: None, timed_out: false });
    }
    let test_diagnostics = step_diagnostics(&ran, DiagnosticFile::Tests, TESTS, &scrub);
    let failed = ran.timed_out || test_diagnostics.iter().any(|d| d.severity == Severity::Error);
    diagnostics.extend(test_diagnostics);
    if failed {
        return Ok(Built { diagnostics, wasm: None, timed_out: ran.timed_out });
    }
    let wasm = match read_wasm(job, "out/tests.wasm")? {
        Ok(wasm) => Some(wasm),
        Err(too_large) => {
            diagnostics.push(too_large);
            None
        }
    };
    Ok(Built { diagnostics, wasm, timed_out: false })
}

/// A compiler invocation with what both steps share: the target, the
/// blessed crates, and test-profile semantics (`cargo test` checks overflow
/// and debug assertions; learners expect the same) at a size-leaning
/// optimisation level, without debug info.
fn compiler(program: &Path, toolchain: &RustToolchain, job: &JobDir) -> Command {
    let mut cmd = command(program, job.path());
    cmd.env("PATH", &toolchain.bin)
        .env("HOME", job.path().join("home"))
        .env("TMPDIR", job.path().join("tmp"))
        .env("CLIPPY_CONF_DIR", &toolchain.conf_dir);
    if let Some(sysroot) = toolchain.bin.parent() {
        cmd.arg("--sysroot").arg(sysroot);
    }
    cmd.args(["--edition", "2024", "--target", "wasm32-wasip1", "--error-format=json"]);
    // Files are passed relative to the job directory, so panic locations in
    // the binary read `src/lib.rs` and `tests/tests.rs`; remapping the job
    // directory (the last matching rule wins) keeps it out of anything rustc
    // records as absolute, such as the working directory. The prebuilt
    // libraries were remapped when the workspace was prepared.
    let job_dir = job.path().display();
    cmd.arg(format!("--remap-path-prefix={job_dir}=.")).arg(format!("--remap-path-prefix={job_dir}/="));
    cmd.args(["-C", "opt-level=s", "-C", "debuginfo=0", "-C", "debug-assertions=on", "-C", "overflow-checks=on"]);
    for (name, path) in &toolchain.externs {
        cmd.arg("--extern").arg(format!("{name}={}", path.display()));
    }
    for dir in &toolchain.deps {
        cmd.arg("-L").arg(format!("dependency={}", dir.display()));
    }
    cmd
}

fn valid_lint(name: &str) -> bool {
    let mut parts = name.split("::");
    let ok = |p: &str| {
        p.starts_with(|c: char| c.is_ascii_lowercase())
            && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    };
    match (parts.next(), parts.next(), parts.next()) {
        (Some(lint), None, _) => ok(lint),
        (Some(tool), Some(lint), None) => ok(tool) && ok(lint),
        _ => false,
    }
}

/// A step's diagnostics, plus an error if it failed without saying why in
/// JSON (a compiler crash, a link failure).
fn step_diagnostics(ran: &Ran, file: DiagnosticFile, path: &str, scrub: &Scrubber) -> Vec<Diagnostic> {
    let (mut diagnostics, other) = parse(&ran.stderr, file, path, scrub);
    let has_error = diagnostics.iter().any(|d| d.severity == Severity::Error);
    if !ran.timed_out && !ran.success() && !has_error {
        let detail = scrub.scrub(other.trim());
        let message = if detail.is_empty() {
            format!("The compiler failed (exit status {:?}).", ran.code())
        } else {
            first_line(&detail)
        };
        diagnostics.push(general(Severity::Error, file, "compiler", message, detail));
    }
    diagnostics
}

#[derive(Deserialize)]
struct RustcDiagnostic {
    #[serde(rename = "$message_type", default)]
    message_type: Option<String>,
    message: String,
    code: Option<RustcCode>,
    level: String,
    #[serde(default)]
    spans: Vec<RustcSpan>,
    rendered: Option<String>,
}

#[derive(Deserialize)]
struct RustcCode {
    code: String,
}

#[derive(Deserialize)]
struct RustcSpan {
    file_name: String,
    line_start: u32,
    line_end: u32,
    column_start: u32,
    column_end: u32,
    is_primary: bool,
    expansion: Option<Box<RustcExpansion>>,
}

#[derive(Deserialize)]
struct RustcExpansion {
    span: RustcSpan,
}

/// rustc's `--error-format=json` stderr: one diagnostic per line. Returns
/// the diagnostics (attributed to `file`, positioned in `path`) and any
/// lines that were not JSON.
pub(crate) fn parse(stderr: &str, file: DiagnosticFile, path: &str, scrub: &Scrubber) -> (Vec<Diagnostic>, String) {
    let mut diagnostics = Vec::new();
    let mut other = String::new();
    for line in stderr.lines() {
        let parsed = line.starts_with('{').then(|| serde_json::from_str::<RustcDiagnostic>(line).ok()).flatten();
        let Some(d) = parsed else {
            if !line.trim().is_empty() {
                other.push_str(line);
                other.push('\n');
            }
            continue;
        };
        if d.message_type.as_deref().is_some_and(|t| t != "diagnostic") {
            continue;
        }
        let severity = match d.level.as_str() {
            "warning" => Severity::Warning,
            level if level.starts_with("error") => Severity::Error,
            _ => continue,
        };
        // The closing tallies ("aborting due to 2 previous errors",
        // "3 warnings emitted") are not findings.
        if d.spans.is_empty()
            && d.code.is_none()
            && (d.message.starts_with("aborting due to") || d.message.ends_with("emitted"))
        {
            continue;
        }
        let (line, column, end_line, end_column) = position(&d.spans, path).unwrap_or_default();
        let rendered = d.rendered.as_deref().unwrap_or(&d.message);
        diagnostics.push(Diagnostic {
            severity,
            file,
            line,
            column,
            end_line,
            end_column,
            code: d.code.map(|c| c.code),
            message: first_line(&scrub.scrub(&d.message)),
            rendered: scrub.scrub(rendered.trim_end()),
        });
    }
    (diagnostics, other)
}

/// Where in `path` a diagnostic points: its primary span if that is in the
/// file, else the place in the file a macro expansion came from, else any
/// span in the file.
fn position(spans: &[RustcSpan], path: &str) -> Option<(u32, u32, u32, u32)> {
    let at = |s: &RustcSpan| (s.line_start, s.column_start, s.line_end, s.column_end);
    for span in spans.iter().filter(|s| s.is_primary) {
        let mut current = Some(span);
        while let Some(s) = current {
            if s.file_name == path {
                return Some(at(s));
            }
            current = s.expansion.as_deref().map(|e| &e.span);
        }
    }
    spans.iter().find(|s| s.file_name == path).map(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured from clippy-driver 1.98.1 on a learner file (trimmed).
    const CLIPPY: &str = r#"{"$message_type":"diagnostic","message":"unused variable: `unused`","code":{"code":"unused_variables","explanation":null},"level":"warning","spans":[{"file_name":"src/lib.rs","byte_start":284,"byte_end":290,"line_start":12,"line_end":12,"column_start":9,"column_end":15,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null}],"children":[],"rendered":"warning: unused variable: `unused`\n  --> src/lib.rs:12:9\n   |\n12 |     let unused = 3;\n   |         ^^^^^^ help: if this is intentional, prefix it with an underscore: `_unused`\n\n"}
{"$message_type":"diagnostic","message":"the loop variable `i` is only used to index `v`","code":{"code":"clippy::needless_range_loop","explanation":null},"level":"warning","spans":[{"file_name":"src/lib.rs","byte_start":320,"byte_end":330,"line_start":14,"line_end":14,"column_start":14,"column_end":24,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null}],"children":[],"rendered":"warning: the loop variable `i` is only used to index `v`\n  --> src/lib.rs:14:14\n"}
{"$message_type":"diagnostic","message":"cannot find value `y` in this scope","code":{"code":"E0425","explanation":"..."},"level":"error","spans":[{"file_name":"/opt/ascend/builder/jobs/abc/src/lib.rs","byte_start":1,"byte_end":2,"line_start":3,"line_end":3,"column_start":5,"column_end":6,"is_primary":false,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null},{"file_name":"<macros>","byte_start":1,"byte_end":2,"line_start":1,"line_end":1,"column_start":1,"column_end":2,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":{"span":{"file_name":"src/lib.rs","byte_start":1,"byte_end":2,"line_start":7,"line_end":7,"column_start":13,"column_end":20,"is_primary":false,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null},"macro_decl_name":"m!","def_site_span":null}}],"children":[],"rendered":"error[E0425]: cannot find value `y` in this scope\n --> /opt/ascend/builder/jobs/abc/src/lib.rs:3:5\n"}
{"$message_type":"diagnostic","message":"aborting due to 1 previous error; 2 warnings emitted","code":null,"level":"error","spans":[],"children":[],"rendered":"error: aborting due to 1 previous error; 2 warnings emitted\n\n"}
{"$message_type":"diagnostic","message":"For more information about this error, try `rustc --explain E0425`.","code":null,"level":"failure-note","spans":[],"children":[],"rendered":"For more information about this error, try `rustc --explain E0425`.\n"}
thread 'rustc' panicked somewhere
"#;

    fn scrubber() -> Scrubber {
        Scrubber::default().for_job(Path::new("/opt/ascend/builder/jobs/abc"))
    }

    #[test]
    fn parses_rustc_json() {
        let (d, other) = parse(CLIPPY, DiagnosticFile::Source, SOURCE, &scrubber());
        assert_eq!(d.len(), 3, "{d:#?}");
        assert_eq!(
            (d[0].severity, d[0].code.as_deref(), d[0].line, d[0].column),
            (Severity::Warning, Some("unused_variables"), 12, 9)
        );
        assert_eq!((d[0].end_line, d[0].end_column), (12, 15));
        assert!(d[0].rendered.starts_with("warning: unused variable") && !d[0].rendered.ends_with('\n'));
        assert_eq!(d[1].code.as_deref(), Some("clippy::needless_range_loop"));
        // The primary span is inside a macro; the position is where the
        // macro was called in the learner's file.
        assert_eq!((d[2].severity, d[2].line, d[2].column), (Severity::Error, 7, 13));
        assert!(d[2].rendered.contains("--> src/lib.rs:3:5"), "{}", d[2].rendered);
        assert!(d.iter().all(|d| d.file == DiagnosticFile::Source));
        assert_eq!(other.trim(), "thread 'rustc' panicked somewhere");
    }

    #[test]
    fn lint_names() {
        for good in ["clippy::unwrap_used", "unused_variables", "clippy::needless-range-loop", "missing_docs"] {
            assert!(valid_lint(good), "{good}");
        }
        for bad in ["", "clippy::", "-Dwarnings", "a::b::c", "Clippy::x", "x y", "--cap-lints"] {
            assert!(!valid_lint(bad), "{bad}");
        }
    }
}
