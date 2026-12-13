//! Grading a program exercise (Rust, Go): the learner's whole file, compiled
//! with the exercise's test file, each test run in its own instance.
//!
//! 1. The exercise's `forbid` rules, matched against the learner's file
//!    with comments removed.
//! 2. The build ([`BuildBackend`]): a wasm test binary and the compiler's
//!    and linters' diagnostics.
//! 3. If it built, the run ([`GradingBackend::run_program`]): one result per
//!    test name the loader derived from the test file.
//! 4. The verdict ([`assemble`]): every test passed, no warning in the
//!    learner's file (the `lint` check), and no forbid rule matched (the
//!    `forbid` check, present only when the exercise has rules).
//!
//! Learner submissions ([`super::submissions`]) and the reference-solution
//! check ([`super::reference`]) both call [`grade`], so a solution passes CI
//! exactly when it would pass for a learner.
use std::time::{Duration, Instant};

use ascend_builder::{BuildError, BuildOutput, BuildRequest, Diagnostic, DiagnosticFile, Language, Severity};
use ascend_grader::{GradeError, ProgramJob, ProgramOutcome, Stop, TestHarness};
use serde::Serialize;

use super::building::BuildBackend;
use super::grading::GradingBackend;
use super::submissions::TestVerdict;
use crate::content::blocks::{ExerciseSpec, ForbidRule, program_language};
use crate::content::source::strip_comments;
use crate::error::{AppError, AppResult};
use crate::metrics::{self, kv};

/// A requirement beyond the tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// `lint` or `forbid`.
    pub id: &'static str,
    pub passed: bool,
    /// A sentence for the learner.
    pub message: String,
}

/// The server's verdict on a program submission.
#[derive(Debug, Clone)]
pub struct ProgramVerdict {
    /// One per test, in the test file's order.
    pub tests: Vec<TestVerdict>,
    /// `lint`, then `forbid` when the exercise has rules.
    pub checks: Vec<Check>,
    /// Everything the compiler and linters reported, both files.
    pub diagnostics: Vec<Diagnostic>,
    /// The error diagnostics, rendered, when the code did not compile.
    pub compile_error: Option<String>,
    /// Time the tests ran, summed; `None` when nothing ran.
    pub runtime_ms: Option<i32>,
}

impl ProgramVerdict {
    /// Tests and checks that passed.
    pub fn passed_count(&self) -> usize {
        self.tests.iter().filter(|t| t.passed).count() + self.checks.iter().filter(|c| c.passed).count()
    }

    /// Tests plus checks.
    pub fn total_count(&self) -> usize {
        self.tests.len() + self.checks.len()
    }

    pub fn passed(&self) -> bool {
        self.total_count() > 0 && self.passed_count() == self.total_count()
    }

    /// What `submissions.results` keeps: one entry per test, as for the
    /// function form (`i`, `p`, `e`) plus the test's name `n`, then one per
    /// check (`c`, `p`, `m`). Every entry has `p`, so counting the passed
    /// entries gives `passed_count`. A failed test's `e` is its error or the
    /// end of its output, clipped: the full output is in the reply, not
    /// stored.
    pub fn results_json(&self) -> serde_json::Value {
        let tests = self.tests.iter().map(|t| {
            let detail = if t.passed { None } else { t.error.clone().or_else(|| t.output.as_deref().map(output_tail)) };
            serde_json::json!({"i": t.index, "p": t.passed, "e": detail, "n": t.name})
        });
        let checks = self.checks.iter().map(|c| serde_json::json!({"c": c.id, "p": c.passed, "m": c.message}));
        serde_json::Value::Array(tests.chain(checks).collect())
    }
}

/// At most the last 500 characters of a test's output.
fn output_tail(output: &str) -> String {
    let chars = output.trim_end().chars().count();
    output.trim_end().chars().skip(chars.saturating_sub(500)).collect()
}

/// A forbid rule the learner's file matched, and the line (1-based) where
/// the first match starts.
#[derive(Debug, Clone, Copy)]
pub struct Forbidden<'a> {
    pub rule: &'a ForbidRule,
    pub line: usize,
}

/// The first rule whose pattern matches the source with comments removed
/// (lines keep their numbers). Patterns were compiled when the content
/// loaded; one that somehow fails to compile now matches nothing.
pub fn forbidden<'a>(rules: &'a [ForbidRule], source: &str, language: Language) -> Option<Forbidden<'a>> {
    if rules.is_empty() {
        return None;
    }
    let code = strip_comments(source, language);
    rules.iter().find_map(|rule| {
        let found = regex::Regex::new(&rule.pattern).ok()?.find(&code)?;
        let line = code[..found.start()].matches('\n').count() + 1;
        Some(Forbidden { rule, line })
    })
}

/// The tools that judge the learner's file, joined with `and` or `or`.
fn tools(language: Language, conjunction: &str) -> String {
    match language {
        Language::Rust => format!("the compiler {conjunction} clippy"),
        Language::Go => format!("the compiler, go vet {conjunction} staticcheck"),
    }
}

/// The verdict from what each step produced. `run` is `None` exactly when
/// the build had errors (there was nothing to run).
pub fn assemble(
    language: Language,
    names: &[String],
    time_limit: Duration,
    rules: &[ForbidRule],
    hit: Option<Forbidden<'_>>,
    build: BuildOutput,
    run: Option<&ProgramOutcome>,
) -> ProgramVerdict {
    let compiled = !build.has_errors() && run.is_some();
    let tests: Vec<TestVerdict> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let name = Some(name.clone());
            let Some(run) = run.filter(|_| compiled) else {
                let error = Some("Not run: the code does not compile.".into());
                return TestVerdict { index, passed: false, error, ms: None, name, output: None };
            };
            match run.tests.get(index) {
                Some(t) => TestVerdict {
                    index,
                    passed: t.passed,
                    error: t.stopped.as_ref().map(|s| stop_message(s, time_limit)),
                    ms: Some(t.ms),
                    name,
                    output: Some(t.output.clone()),
                },
                None => TestVerdict {
                    index,
                    passed: false,
                    error: Some("No result was reported for this test.".into()),
                    ms: None,
                    name,
                    output: None,
                },
            }
        })
        .collect();

    let warnings = build
        .diagnostics
        .iter()
        .filter(|d| d.file == DiagnosticFile::Source && d.severity == Severity::Warning)
        .count();
    let lint = match (compiled, warnings) {
        (false, _) => Check {
            id: "lint",
            passed: false,
            message: format!(
                "Not checked: the code does not compile, so {} could not check it.",
                tools(language, "and")
            ),
        },
        (true, 0) => {
            Check { id: "lint", passed: true, message: format!("No warnings from {}.", tools(language, "or")) }
        }
        (true, n) => Check {
            id: "lint",
            passed: false,
            message: format!(
                "{} reported {n} warning{} in your code. The exercise passes only when there are none.",
                capitalise(&tools(language, "and")),
                if n == 1 { "" } else { "s" }
            ),
        },
    };
    let mut checks = vec![lint];
    if !rules.is_empty() {
        checks.push(match hit {
            Some(hit) => {
                Check { id: "forbid", passed: false, message: format!("Line {}: {}", hit.line, hit.rule.message) }
            }
            None => Check { id: "forbid", passed: true, message: "Your code follows this exercise's rules.".into() },
        });
    }

    let errors: Vec<String> = build
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| if d.rendered.trim().is_empty() { d.message.clone() } else { d.rendered.trim_end().to_string() })
        .collect();
    let runtime_ms = run.filter(|_| compiled).map(|r| {
        let ms: f64 = r.tests.iter().map(|t| t.ms).sum();
        ms.round().min(f64::from(i32::MAX)) as i32
    });
    ProgramVerdict {
        tests,
        checks,
        diagnostics: build.diagnostics,
        compile_error: (!errors.is_empty()).then(|| errors.join("\n\n")),
        runtime_ms,
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Why a test was stopped, for the learner. Each test has its own limit
/// here (the function form's budget covers all cases together).
fn stop_message(stop: &Stop, limit: Duration) -> String {
    match stop {
        Stop::TimeLimit => format!(
            "Time limit exceeded ({:.1} s for this test). Check for an infinite loop, a deadlock, or a wait that never ends.",
            limit.as_secs_f64()
        ),
        Stop::StackOverflow => stop.message(limit),
        // The detail is the output's tail and then the cause; the output is
        // shown with the test already, so only the cause goes here.
        Stop::Crashed(detail) => match detail.trim().lines().last() {
            Some(cause) => format!("The test crashed: {cause}"),
            None => "The test crashed.".into(),
        },
    }
}

/// Grades `code` against a program exercise in `language` (which the
/// exercise offers), as a learner's submission is graded.
pub async fn grade(
    builder: &BuildBackend,
    grader: &GradingBackend,
    exercise: &ExerciseSpec,
    language_name: &str,
    code: &str,
) -> AppResult<ProgramVerdict> {
    let (Some(language), Some(tests), Some(names)) = (
        program_language(language_name),
        exercise.test_file.get(language_name),
        exercise.test_names.get(language_name),
    ) else {
        return Err(AppError::Internal(format!("exercise {} has no {language_name} test file", exercise.id)));
    };
    let label = match language {
        Language::Rust => "rust",
        Language::Go => "go",
    };
    let m = metrics::get();
    let hit = forbidden(&exercise.forbid, code, language);

    let request =
        BuildRequest { language, source: code.to_string(), tests: tests.clone(), lints: exercise.lints.clone() };
    let build = builder.build(request).await.map_err(|e| {
        let outcome = if matches!(e, BuildError::Busy) { "busy" } else { "error" };
        m.builder_builds.add(1, &[kv("language", label), kv("outcome", outcome)]);
        match e {
            BuildError::Busy => AppError::Unavailable {
                message: "every compiler is busy; try again in a few seconds".into(),
                retry_after_secs: Some(5),
            },
            other => AppError::internal(other),
        }
    })?;
    m.builder_duration.record(build.elapsed_ms as f64 / 1000.0, &[kv("language", label)]);
    let built = !build.has_errors();
    m.builder_builds.add(1, &[kv("language", label), kv("outcome", if built { "built" } else { "compile_error" })]);

    let time_limit = Duration::from_millis(u64::from(exercise.time_limit_ms));
    let wasm = match (&build.wasm, built) {
        (Some(wasm), true) => Some(wasm.clone()),
        (None, true) => return Err(AppError::Internal("the build reported no errors and no binary".into())),
        (_, false) => None,
    };
    let outcome = match wasm {
        None => {
            m.grader_runs.add(1, &[kv("language", label), kv("outcome", "compile_error")]);
            None
        }
        Some(wasm) => {
            let harness = match language {
                Language::Rust => TestHarness::Libtest,
                Language::Go => TestHarness::GoTest,
            };
            let job = ProgramJob { harness, wasm, tests: names.clone(), time_limit };
            let started = Instant::now();
            let outcome = grader.run_program(job).await.map_err(|e| {
                let outcome = if matches!(e, GradeError::Busy) { "busy" } else { "error" };
                m.grader_runs.add(1, &[kv("language", label), kv("outcome", outcome)]);
                match e {
                    GradeError::Busy => AppError::Unavailable {
                        message: "every code runner is busy; try again in a few seconds".into(),
                        retry_after_secs: Some(5),
                    },
                    other => AppError::internal(other),
                }
            })?;
            if let Some(reason) = &outcome.load_error {
                // The builder made a module the grader will not run: a fault
                // between the two services, not the learner's.
                tracing::error!(exercise = %exercise.id, language = label, %reason, "grader refused a built test binary");
                m.grader_runs.add(1, &[kv("language", label), kv("outcome", "error")]);
                return Err(AppError::Internal(format!("grader refused the test binary: {reason}")));
            }
            let total = started.elapsed();
            m.grader_duration.record(outcome.elapsed.as_secs_f64(), &[kv("language", label)]);
            m.grader_queue_wait.record(total.saturating_sub(outcome.elapsed).as_secs_f64(), &[]);
            let result = if outcome.tests.iter().any(|t| t.stopped == Some(Stop::TimeLimit)) {
                "time_limit"
            } else if outcome.tests.iter().any(|t| t.stopped.is_some()) {
                "crashed"
            } else if outcome.tests.iter().all(|t| t.passed) {
                "passed"
            } else {
                "failed"
            };
            m.grader_runs.add(1, &[kv("language", label), kv("outcome", result)]);
            Some(outcome)
        }
    };
    Ok(assemble(language, names, time_limit, &exercise.forbid, hit, build, outcome.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ascend_grader::TestRun;

    fn diagnostic(severity: Severity, file: DiagnosticFile, code: &str, rendered: &str) -> Diagnostic {
        Diagnostic {
            severity,
            file,
            line: 3,
            column: 5,
            end_line: 3,
            end_column: 9,
            code: Some(code.into()),
            message: format!("{code} message"),
            rendered: rendered.into(),
        }
    }

    fn built(diagnostics: Vec<Diagnostic>) -> BuildOutput {
        BuildOutput { diagnostics, wasm: Some(b"\0asm\x01\0\0\0".to_vec()), elapsed_ms: 80 }
    }

    fn ran(results: &[(bool, &str, Option<Stop>)]) -> ProgramOutcome {
        ProgramOutcome {
            load_error: None,
            tests: results
                .iter()
                .map(|(passed, output, stopped)| TestRun {
                    passed: *passed,
                    output: (*output).into(),
                    ms: 1.25,
                    stopped: stopped.clone(),
                })
                .collect(),
            budget: Duration::from_millis(6500),
            elapsed: Duration::from_millis(40),
        }
    }

    fn names() -> Vec<String> {
        vec!["adds".into(), "subtracts".into()]
    }

    fn rules() -> Vec<ForbidRule> {
        vec![ForbidRule { pattern: r"\.clone\(\)".into(), message: "Solve this without cloning.".into() }]
    }

    const LIMIT: Duration = Duration::from_secs(3);

    #[test]
    fn all_green() {
        let rules = rules();
        let run = ran(&[(true, "", None), (true, "printed\n", None)]);
        let v = assemble(Language::Rust, &names(), LIMIT, &rules, None, built(vec![]), Some(&run));
        assert!(v.passed());
        assert_eq!((v.passed_count(), v.total_count()), (4, 4));
        assert_eq!(v.tests[1].name.as_deref(), Some("subtracts"));
        assert_eq!(v.tests[1].output.as_deref(), Some("printed\n"));
        assert_eq!(v.tests[0].ms, Some(1.25));
        assert_eq!(v.checks.iter().map(|c| (c.id, c.passed)).collect::<Vec<_>>(), [("lint", true), ("forbid", true)]);
        assert_eq!(v.compile_error, None);
        assert_eq!(v.runtime_ms, Some(3));
        let stored = v.results_json();
        assert_eq!(stored[0], serde_json::json!({"i": 0, "p": true, "e": null, "n": "adds"}));
        assert_eq!(stored[2]["c"], "lint");
        assert_eq!(stored.as_array().unwrap().iter().filter(|e| e["p"] == true).count(), v.passed_count());
    }

    #[test]
    fn no_forbid_check_without_rules() {
        let run = ran(&[(true, "", None), (true, "", None)]);
        let v = assemble(Language::Go, &names(), LIMIT, &[], None, built(vec![]), Some(&run));
        assert_eq!(v.checks.len(), 1);
        assert_eq!((v.passed_count(), v.total_count()), (3, 3));
        assert!(v.checks[0].message.contains("go vet"), "{}", v.checks[0].message);
    }

    #[test]
    fn compile_error_fails_every_test_and_the_lint_check() {
        let rules = rules();
        let build = BuildOutput {
            diagnostics: vec![
                diagnostic(Severity::Error, DiagnosticFile::Source, "E0308", "error[E0308]: mismatched types\n"),
                diagnostic(Severity::Warning, DiagnosticFile::Source, "unused_variables", "warning: unused"),
                diagnostic(Severity::Error, DiagnosticFile::Source, "build_timeout", ""),
            ],
            wasm: None,
            elapsed_ms: 120,
        };
        let hit = forbidden(&rules, "fn f(s: &String) -> String { s.clone() }", Language::Rust);
        let v = assemble(Language::Rust, &names(), LIMIT, &rules, hit, build, None);
        assert!(!v.passed());
        assert_eq!((v.passed_count(), v.total_count()), (0, 4));
        assert!(v.tests.iter().all(|t| !t.passed && t.error.as_deref() == Some("Not run: the code does not compile.")));
        assert!(v.tests.iter().all(|t| t.ms.is_none() && t.output.is_none() && t.name.is_some()));
        assert!(!v.checks[0].passed);
        assert!(v.checks[0].message.contains("does not compile"));
        // Forbid is still evaluated.
        assert_eq!((v.checks[1].passed, v.checks[1].message.as_str()), (false, "Line 1: Solve this without cloning."));
        assert_eq!(v.compile_error.as_deref(), Some("error[E0308]: mismatched types\n\nbuild_timeout message"));
        assert_eq!(v.diagnostics.len(), 3);
        assert_eq!(v.runtime_ms, None);
    }

    #[test]
    fn failing_test_keeps_its_output_and_a_stop_says_why() {
        let run = ran(&[
            (false, "thread 'adds' panicked:\nassertion `left == right` failed\n  left: 1\n right: 3", None),
            (false, "", Some(Stop::TimeLimit)),
        ]);
        let v = assemble(Language::Rust, &names(), LIMIT, &[], None, built(vec![]), Some(&run));
        assert_eq!((v.passed_count(), v.total_count()), (1, 3));
        assert_eq!(v.tests[0].error, None);
        assert!(v.tests[0].output.as_deref().unwrap().contains("left: 1"));
        assert!(v.tests[1].error.as_deref().unwrap().starts_with("Time limit exceeded (3.0 s for this test)."));
        assert_eq!(
            v.results_json()[0]["e"],
            "thread 'adds' panicked:\nassertion `left == right` failed\n  left: 1\n right: 3"
        );
        let crashed = ran(&[
            (false, "x", Some(Stop::Crashed("some output\nout of bounds memory access".into()))),
            (true, "", None),
        ]);
        let v = assemble(Language::Rust, &names(), LIMIT, &[], None, built(vec![]), Some(&crashed));
        assert_eq!(v.tests[0].error.as_deref(), Some("The test crashed: out of bounds memory access"));
    }

    #[test]
    fn lint_only_failure_with_every_test_green() {
        let rules = rules();
        let build = built(vec![
            diagnostic(Severity::Warning, DiagnosticFile::Source, "clippy::needless_range_loop", "warning: ..."),
            diagnostic(Severity::Warning, DiagnosticFile::Source, "unused_mut", "warning: ..."),
            // The test file's warnings never count against the learner.
            diagnostic(Severity::Warning, DiagnosticFile::Tests, "vet", "warning: ..."),
        ]);
        let run = ran(&[(true, "", None), (true, "", None)]);
        let v = assemble(Language::Rust, &names(), LIMIT, &rules, None, build, Some(&run));
        assert!(!v.passed());
        assert_eq!((v.passed_count(), v.total_count()), (3, 4));
        assert!(!v.checks[0].passed);
        assert!(
            v.checks[0].message.starts_with("The compiler and clippy reported 2 warnings"),
            "{}",
            v.checks[0].message
        );
        assert_eq!(v.compile_error, None);
        // Only warnings in the test file: the lint check passes.
        let build = built(vec![diagnostic(Severity::Warning, DiagnosticFile::Tests, "SA4006", "")]);
        let v = assemble(Language::Go, &names(), LIMIT, &rules, None, build, Some(&run));
        assert!(v.passed());
    }

    #[test]
    fn forbid_only_failure() {
        let rules = rules();
        let source = "// do not .clone() here\npub fn f(s: &str) -> String { s.to_owned() }";
        assert!(forbidden(&rules, source, Language::Rust).is_none(), "comments do not count");
        let source = "/* a\nblock */\npub fn f(s: &String) -> String {\n    s.clone()\n}";
        let hit = forbidden(&rules, source, Language::Rust);
        assert_eq!(hit.map(|h| h.line), Some(4), "lines keep their numbers");
        let run = ran(&[(true, "", None), (true, "", None)]);
        let v = assemble(Language::Rust, &names(), LIMIT, &rules, hit, built(vec![]), Some(&run));
        assert_eq!((v.passed_count(), v.total_count()), (3, 4));
        assert_eq!(
            v.checks[1],
            Check { id: "forbid", passed: false, message: "Line 4: Solve this without cloning.".into() }
        );
        // A pattern inside a string literal still counts: only comments go.
        assert!(forbidden(&rules, r#"const S: &str = ".clone()";"#, Language::Rust).is_some());
    }
}
