//! Go: `go test -c` for the binary, with `go vet` and staticcheck beside it for warnings.
//!
//! Findings in the test file (from vet or staticcheck) are the exercise
//! author's, not the learner's: they are reported with `file: tests`, so they
//! never fail the learner's lint check. A test file that does not compile is
//! an error like any other (there is no binary), attributed to `tests`.
use std::path::Path;

use serde::Deserialize;
use tokio::process::Command;
use tokio::time::Instant;

use crate::builder::{Built, JobDir, file_too_large, read_wasm};
use crate::diagnostics::{Scrubber, first_line, general};
use crate::process::{Ran, command, run};
use crate::workspace::{GoToolchain, Workspace};
use crate::{BuildError, BuildRequest, Diagnostic, DiagnosticFile, Severity, silencing};

const SOURCE: &str = "exercise.go";
const TESTS: &str = "exercise_test.go";
const BINARY: &str = "exercise.test.wasm";

/// The environment every Go step runs with, apart from the per-job paths.
/// `scripts/builder-toolchains.sh` warms the build cache with exactly these
/// settings: a different `GOFLAGS` (or `GOOS`, `CGO_ENABLED`) changes every
/// cache key and makes each job rebuild the standard library.
pub(crate) const ENV: [(&str, &str); 10] = [
    ("GOOS", "wasip1"),
    ("GOARCH", "wasm"),
    ("CGO_ENABLED", "0"),
    // No network: modules come from the prepared module cache only.
    ("GOPROXY", "off"),
    ("GOSUMDB", "off"),
    // `-mod=mod`: a job's go.mod may be adjusted in the job directory, never
    // fetched. `-trimpath`: file names in the binary (and so in panics) read
    // `exercise/exercise.go`, not the job directory.
    ("GOFLAGS", "-mod=mod -trimpath"),
    // Never download another toolchain because of a `go` line.
    ("GOTOOLCHAIN", "local"),
    ("GOENV", "off"),
    ("GOWORK", "off"),
    ("GOTELEMETRY", "off"),
];

pub(crate) async fn build(
    workspace: &Workspace,
    job: &JobDir,
    req: &BuildRequest,
    deadline: Instant,
) -> Result<Built, BuildError> {
    let toolchain = &workspace.go;
    let scrub = workspace.scrub.for_job(job.path());
    if let Some(invalid) = req.lints.iter().find(|l| !valid_check(l)) {
        let message = format!("`{invalid}` is not a staticcheck check id (expected one like `SA4006` or `ST1003`)");
        let diagnostic = general(Severity::Error, DiagnosticFile::Tests, "invalid_lint", message, String::new());
        return Ok(Built { diagnostics: vec![diagnostic], wasm: None, timed_out: false });
    }
    job.write("go.mod", &toolchain.go_mod)?;
    job.write("go.sum", &toolchain.go_sum)?;
    job.write(SOURCE, &req.source)?;
    job.write(TESTS, &req.tests)?;

    // The binary and the linters side by side: the linters do not need the
    // binary, and linking is most of a build. If the package does not
    // compile, what the linters said is dropped.
    let mut test = go(&toolchain.go, toolchain, job);
    test.args(["test", "-c", "-vet=off", "-ldflags=-s -w", "-o", BINARY, "."]);
    let mut vet = go(&toolchain.go, toolchain, job);
    vet.args(["vet", "."]);
    let staticcheck = toolchain.staticcheck.as_deref().map(|program| {
        let mut cmd = go(program, toolchain, job);
        cmd.env("STATICCHECK_CACHE", &toolchain.staticcheck_cache);
        cmd.args(["-f", "json", "-tests=true"]);
        if !req.lints.is_empty() {
            cmd.arg("-checks").arg(format!("inherit,{}", req.lints.join(",")));
        }
        cmd.arg(".");
        cmd
    });
    let (ran, vet, staticcheck) =
        tokio::join!(run(test, deadline, job.limits()), run(vet, deadline, job.limits()), async {
            match staticcheck {
                Some(cmd) => Some(run(cmd, deadline, job.limits()).await),
                None => None,
            }
        });
    let (ran, vet, staticcheck) = (ran?, vet?, staticcheck.transpose()?);
    if [Some(&ran), Some(&vet), staticcheck.as_ref()].into_iter().flatten().any(|r| r.file_too_large) {
        return Ok(Built { diagnostics: vec![file_too_large(job.limits())], wasm: None, timed_out: false });
    }
    if ran.timed_out {
        return Ok(Built { diagnostics: vec![], wasm: None, timed_out: true });
    }
    if !ran.success() {
        let output = format!("{}\n{}", ran.stderr, ran.stdout);
        let (mut diagnostics, other) = parse_text(&output, Severity::Error, None, &scrub);
        if !diagnostics.iter().any(|d| d.severity == Severity::Error) {
            let detail = scrub.scrub(other.trim());
            let message = if detail.is_empty() { "The Go build failed.".to_string() } else { first_line(&detail) };
            diagnostics.push(general(Severity::Error, DiagnosticFile::Source, "compiler", message, detail));
        }
        return Ok(Built { diagnostics, wasm: None, timed_out: false });
    }

    // staticcheck honours `//lint:ignore` and `//lint:file-ignore` in the
    // learner's file; each is a warning of its own (crate::silencing).
    let mut diagnostics = silencing::go(&req.source, SOURCE);
    let mut timed_out = vet.timed_out;
    diagnostics
        .extend(lint_diagnostics(&vet, "vet", &scrub, |text| parse_text(text, Severity::Warning, Some("vet"), &scrub)));
    if let Some(sc) = &staticcheck {
        timed_out |= sc.timed_out;
        diagnostics.extend(lint_diagnostics(sc, "staticcheck", &scrub, |text| parse_staticcheck(text, &scrub)));
    }
    if timed_out {
        return Ok(Built { diagnostics, wasm: None, timed_out: true });
    }
    let wasm = match read_wasm(job, BINARY)? {
        Ok(wasm) => Some(wasm),
        Err(too_large) => {
            diagnostics.push(too_large);
            None
        }
    };
    Ok(Built { diagnostics, wasm, timed_out: false })
}

fn go(program: &Path, toolchain: &GoToolchain, job: &JobDir) -> Command {
    let mut cmd = command(program, job.path());
    cmd.envs(ENV)
        // staticcheck runs `go list`.
        .env("PATH", toolchain.goroot.join("bin"))
        .env("GOROOT", &toolchain.goroot)
        .env("GOCACHE", &toolchain.cache)
        .env("GOMODCACHE", &toolchain.modcache)
        .env("HOME", job.path().join("home"))
        .env("TMPDIR", job.path().join("tmp"));
    cmd
}

/// A linter's findings. Exit status 1 means "found something"; output the
/// parser does not recognise is kept as a warning on the exercise's side
/// (it fails nobody, and shows up when an author tries the exercise).
fn lint_diagnostics(
    ran: &Ran,
    tool: &str,
    scrub: &Scrubber,
    parse: impl Fn(&str) -> (Vec<Diagnostic>, String),
) -> Vec<Diagnostic> {
    if ran.timed_out {
        return vec![];
    }
    let (mut diagnostics, other) = parse(&format!("{}\n{}", ran.stdout, ran.stderr));
    let other = scrub.scrub(other.trim());
    if !other.is_empty() && !matches!(ran.code(), Some(0)) {
        tracing::warn!(tool, output = %other, "unrecognised linter output");
        diagnostics.push(general(Severity::Warning, DiagnosticFile::Tests, tool, first_line(&other), other));
    }
    diagnostics
}

fn valid_check(id: &str) -> bool {
    let id = id.strip_prefix('-').unwrap_or(id);
    !id.is_empty() && id.len() <= 16 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'*')
}

fn file_of(name: &str) -> DiagnosticFile {
    if Path::new(name).file_name().is_some_and(|n| n == SOURCE) {
        DiagnosticFile::Source
    } else {
        DiagnosticFile::Tests
    }
}

/// `file:line:col: message` lines (the compiler's and vet's), each with any
/// tab-indented lines after it. `#` headers are dropped; other lines are
/// returned unparsed.
pub(crate) fn parse_text(
    output: &str,
    severity: Severity,
    code: Option<&str>,
    scrub: &Scrubber,
) -> (Vec<Diagnostic>, String) {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut other = String::new();
    let mut continues = false;
    for raw in output.lines() {
        let line = scrub.scrub(raw);
        if continues && (line.starts_with('\t') || line.starts_with("    ")) {
            if let Some(last) = diagnostics.last_mut() {
                last.rendered.push('\n');
                last.rendered.push_str(&line);
            }
            continue;
        }
        continues = false;
        if line.trim().is_empty() || line.starts_with('#') || line.trim() == "too many errors" {
            continue;
        }
        let text = line.strip_prefix("vet: ").unwrap_or(&line);
        let text = text.strip_prefix("./").unwrap_or(text);
        match located(text) {
            Some((name, at_line, column, message)) => {
                diagnostics.push(Diagnostic {
                    severity,
                    file: file_of(name),
                    line: at_line,
                    column,
                    end_line: at_line,
                    end_column: column,
                    code: code.map(str::to_owned),
                    message: message.to_string(),
                    rendered: text.to_string(),
                });
                continues = true;
            }
            None => {
                other.push_str(&line);
                other.push('\n');
            }
        }
    }
    (diagnostics, other)
}

/// Splits `name.go:12:5: message` (or `name.go:12: message`).
fn located(text: &str) -> Option<(&str, u32, u32, &str)> {
    let (name, rest) = text.split_once(':')?;
    if !(name.ends_with(".go") || name.ends_with("go.mod")) || name.contains(' ') {
        return None;
    }
    let (line, rest) = rest.split_once(':')?;
    let line = line.parse().ok()?;
    let (column, rest) = match rest.split_once(':') {
        Some((column, rest)) if column.parse::<u32>().is_ok() => (column.parse().ok()?, rest),
        _ => (0, rest),
    };
    Some((name, line, column, rest.trim()))
}

#[derive(Deserialize)]
struct Finding {
    code: String,
    location: Location,
    end: Option<Location>,
    message: String,
}

#[derive(Deserialize)]
struct Location {
    file: String,
    line: u32,
    column: u32,
}

/// `staticcheck -f json`: one finding per line.
pub(crate) fn parse_staticcheck(output: &str, scrub: &Scrubber) -> (Vec<Diagnostic>, String) {
    let mut diagnostics = Vec::new();
    let mut other = String::new();
    for line in output.lines().filter(|l| !l.trim().is_empty()) {
        let Some(f) = line.starts_with('{').then(|| serde_json::from_str::<Finding>(line).ok()).flatten() else {
            other.push_str(line);
            other.push('\n');
            continue;
        };
        // The build step already reported anything that does not compile.
        if f.code == "compile" {
            continue;
        }
        let name = scrub.scrub(&f.location.file);
        let end = f.end.as_ref().unwrap_or(&f.location);
        let message = scrub.scrub(&f.message);
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            file: file_of(&name),
            line: f.location.line,
            column: f.location.column,
            end_line: end.line,
            end_column: end.column,
            rendered: format!("{name}:{}:{}: {message} ({})", f.location.line, f.location.column, f.code),
            message: first_line(&message),
            code: Some(f.code),
        });
    }
    (diagnostics, other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scrubber() -> Scrubber {
        let mut s = Scrubber::default();
        s.add(Path::new("/opt/ascend/builder"), "<builder>");
        s.for_job(Path::new("/opt/ascend/builder/jobs/abc"))
    }

    #[test]
    fn parses_compile_errors() {
        // Captured from `go test -c` (Go 1.27.1), plus a module error.
        let output = "# exercise [exercise.test]\n\
            ./exercise.go:10:2: declared and not used: x\n\
            ./exercise.go:16:41: undefined: undefinedThing\n\
            ./exercise_test.go:5:9: undefined: Missing\n\
            exercise.go:3:8: no required module provides package github.com/foo/bar; to add it:\n\
            \tgo get github.com/foo/bar\n\
            too many errors\n";
        let (d, other) = parse_text(output, Severity::Error, None, &scrubber());
        assert_eq!(other, "");
        assert_eq!(d.len(), 4, "{d:#?}");
        assert_eq!((d[0].file, d[0].line, d[0].column), (DiagnosticFile::Source, 10, 2));
        assert_eq!(d[0].message, "declared and not used: x");
        assert_eq!(d[0].rendered, "exercise.go:10:2: declared and not used: x");
        assert_eq!((d[2].file, d[2].line), (DiagnosticFile::Tests, 5));
        assert!(d[3].rendered.ends_with("\n\tgo get github.com/foo/bar"), "{}", d[3].rendered);
        assert!(d.iter().all(|d| d.severity == Severity::Error && d.code.is_none()));
    }

    #[test]
    fn parses_vet_output() {
        let output = "# exercise\n# [exercise]\n\
            exercise.go:11:27: self-assignment of x\n\
            exercise_test.go:22:2: self-assignment of y\n\
            vet: ./exercise.go:14:14: fmt.Printf format %d has arg \"oops\" of wrong type string\n";
        let (d, other) = parse_text(output, Severity::Warning, Some("vet"), &scrubber());
        assert_eq!(other, "");
        let got: Vec<_> = d.iter().map(|d| (d.file, d.line, d.column, d.code.as_deref())).collect();
        assert_eq!(
            got,
            [
                (DiagnosticFile::Source, 11, 27, Some("vet")),
                (DiagnosticFile::Tests, 22, 2, Some("vet")),
                (DiagnosticFile::Source, 14, 14, Some("vet")),
            ]
        );
    }

    #[test]
    fn unrecognised_lines_are_returned() {
        let (d, other) = parse_text(
            "go: updates to go.mod needed\nno Go files in /opt/ascend/builder/jobs/abc\n",
            Severity::Error,
            None,
            &scrubber(),
        );
        assert!(d.is_empty());
        assert_eq!(other, "go: updates to go.mod needed\nno Go files in .\n");
    }

    #[test]
    fn parses_staticcheck_json() {
        let output = r#"{"code":"SA4018","severity":"error","location":{"file":"/opt/ascend/builder/jobs/abc/exercise.go","line":11,"column":27},"end":{"file":"/opt/ascend/builder/jobs/abc/exercise.go","line":11,"column":32},"message":"self-assignment of x to x"}
{"code":"SA4018","severity":"error","location":{"file":"/opt/ascend/builder/jobs/abc/exercise_test.go","line":22,"column":2},"end":{"file":"/opt/ascend/builder/jobs/abc/exercise_test.go","line":22,"column":7},"message":"self-assignment of y to y"}
{"code":"compile","severity":"error","location":{"file":"/opt/ascend/builder/jobs/abc/exercise.go","line":1,"column":1},"message":"x"}
"#;
        let (d, other) = parse_staticcheck(output, &scrubber());
        assert_eq!(other, "");
        assert_eq!(d.len(), 2);
        assert_eq!(
            (d[0].file, d[0].line, d[0].column, d[0].end_line, d[0].end_column, d[0].code.as_deref()),
            (DiagnosticFile::Source, 11, 27, 11, 32, Some("SA4018"))
        );
        assert_eq!(d[0].rendered, "exercise.go:11:27: self-assignment of x to x (SA4018)");
        assert_eq!(d[1].file, DiagnosticFile::Tests);
    }

    /// A job only hits the warm cache if the script warmed it with the same
    /// settings.
    #[test]
    fn the_script_warms_the_cache_with_the_job_environment() {
        let script = include_str!("../../../scripts/builder-toolchains.sh");
        for (key, value) in ENV {
            let (plain, quoted) = (format!(" {key}={value}"), format!(" {key}=\"{value}\""));
            assert!(script.contains(&plain) || script.contains(&quoted), "the script does not set {key}={value}");
        }
    }

    #[test]
    fn check_ids() {
        for good in ["SA4006", "ST1003", "-ST1000", "SA*"] {
            assert!(valid_check(good), "{good}");
        }
        for bad in ["", "-", "SA 1", "inherit,all", "--checks", "a/b"] {
            assert!(!valid_check(bad), "{bad}");
        }
    }
}
