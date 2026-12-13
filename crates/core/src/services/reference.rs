//! Reference solutions, graded by the server.
//!
//! Every exercise and problem must have a solution in each language it
//! offers, and each must pass every test when the server's grader runs it,
//! exactly as a learner's submission is run. Without this, an exercise whose
//! tests pass in the browser (V8, Pyodide) but not on the server (QuickJS,
//! CPython for WASI) would only be found by a learner.
//!
//! Layout, at the repository root (not embedded in the binary, never served):
//!
//! ```text
//! solutions/exercises/<lesson-slug>/<exercise-id>.py
//! solutions/exercises/<lesson-slug>/<exercise-id>.js
//! solutions/exercises/<lesson-slug>/<exercise-id>.rs
//! solutions/exercises/<lesson-slug>/<exercise-id>.go
//! solutions/problems/<problem-slug>.js
//! ```
//!
//! A problem's Python reference is the code in its own `## Solution`
//! section, which learners can read. TypeScript is graded as the JavaScript
//! the browser strips it to, so the `.js` solution covers it.
//!
//! Program exercises (Rust, Go) go through [`programs::grade`], the path a
//! learner's submission takes: the solution must pass every test, the lint
//! check and the forbid rules, and the starter must *not* pass (an exercise
//! whose starter already passes teaches nothing). They need a builder
//! workspace; without one they are skipped and counted in
//! [`Report::skipped`].
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ascend_builder::{Builder, DiagnosticFile, Language as BuildLanguage, Severity};
use ascend_grader::{Grader, Job, Language};
use futures::StreamExt;

use super::building::BuildBackend;
use super::grading::GradingBackend;
use super::programs::{self, ProgramVerdict};
use super::submissions::{expected, verdicts};
use crate::content::blocks::{ExerciseSpec, program_language};
use crate::content::{Curriculum, TestCase};

/// Something wrong with one target in one language.
#[derive(Debug, Clone)]
pub struct Finding {
    /// `lesson-slug#exercise-id` or `problem-slug`.
    pub target: String,
    pub language: &'static str,
    /// Empty when the solution file is missing.
    pub failures: Vec<String>,
}

impl Finding {
    pub fn is_missing(&self) -> bool {
        self.failures.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Exercises,
    Problems,
}

#[derive(Debug, Default)]
pub struct Report {
    pub graded: usize,
    pub findings: Vec<Finding>,
    /// Program exercises (target and language) not checked because no
    /// builder was given.
    pub skipped: usize,
}

struct Case {
    target: String,
    language: &'static str,
    code: Option<String>,
    form: Form,
}

enum Form {
    Function { entry: String, tests: Vec<TestCase>, time_limit_ms: u32 },
    Program { exercise: Box<ExerciseSpec>, starter: String },
}

fn lang(name: &str) -> Option<(&'static str, Language, &'static str)> {
    match name {
        "python" => Some(("python", Language::Python, "py")),
        "javascript" => Some(("javascript", Language::JavaScript, "js")),
        _ => None, // typescript runs as its JavaScript
    }
}

fn program_lang(name: &str) -> Option<(&'static str, &'static str)> {
    match program_language(name)? {
        BuildLanguage::Rust => Some(("rust", "rs")),
        BuildLanguage::Go => Some(("go", "go")),
    }
}

/// The files as the builder names them in its own messages.
fn file_name(language: &str, file: DiagnosticFile) -> &'static str {
    match (language, file) {
        ("rust", DiagnosticFile::Source) => "src/lib.rs",
        ("rust", DiagnosticFile::Tests) => "tests/tests.rs",
        (_, DiagnosticFile::Source) => "exercise.go",
        (_, DiagnosticFile::Tests) => "exercise_test.go",
    }
}

/// A line the test framework prints around a test's own output (Go's
/// `=== RUN`, `--- FAIL`, `FAIL`; libtest's `running 1 test`, the
/// backtrace note), which says nothing about why it failed.
fn framing(line: &str) -> bool {
    line.is_empty()
        || matches!(line, "FAIL" | "PASS" | "failures:")
        || ["=== RUN", "--- FAIL", "exit status", "running ", "test result:", "note: run with"]
            .iter()
            .any(|p| line.starts_with(p))
        || (line.starts_with("test ") && line.ends_with("FAILED"))
}

/// Why a reference solution did not pass: each failing test with the last
/// line of what it said, each error and each warning in the solution's file
/// (`file:line: code message`), and the forbid rule it hit.
fn program_failures(language: &str, v: &ProgramVerdict) -> Vec<String> {
    let mut out = Vec::new();
    for d in &v.diagnostics {
        if d.severity == Severity::Error || d.file == DiagnosticFile::Source {
            let kind = if d.severity == Severity::Error { "error" } else { "warning" };
            out.push(format!(
                "{kind} {}:{}: {}{}",
                file_name(language, d.file),
                d.line,
                d.code.as_deref().map(|c| format!("{c} ")).unwrap_or_default(),
                d.message
            ));
        }
    }
    let compiled = v.compile_error.is_none();
    for t in v.tests.iter().filter(|t| !t.passed && compiled) {
        let said = t.error.as_deref().or(t.output.as_deref()).unwrap_or("");
        let last = said.lines().rev().map(str::trim).find(|l| !framing(l)).unwrap_or("no output");
        out.push(format!(
            "test {} failed: {}",
            t.name.as_deref().unwrap_or("?"),
            last.chars().take(200).collect::<String>()
        ));
    }
    for c in v.checks.iter().filter(|c| !c.passed && c.id == "forbid") {
        out.push(format!("forbid: {}", c.message));
    }
    if out.is_empty() && !v.passed() {
        out.push("did not pass".into());
    }
    out
}

fn python_fences(markdown: &str) -> Option<String> {
    static FENCE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?s)```python\n(.*?)```").expect("valid regex"));
    let code: Vec<&str> = FENCE.captures_iter(markdown).map(|c| c.get(1).map_or("", |m| m.as_str())).collect();
    (!code.is_empty()).then(|| code.join("\n\n"))
}

/// Grades every reference solution whose target starts with `filter` (all when
/// `None`), `parallel` at a time.
/// Grades every reference solution whose target starts with `filter` (all
/// when `None`), `parallel` at a time. Program exercises need `builder`;
/// without it they are skipped (see [`Report::skipped`]).
pub async fn check(
    curriculum: &Curriculum,
    grader: &Grader,
    builder: Option<&Builder>,
    solutions: &Path,
    filter: Option<&str>,
    scope: Scope,
    parallel: usize,
) -> Report {
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).ok();
    let mut cases = Vec::new();
    let mut skipped = 0;
    for lesson in curriculum.lessons.values().filter(|_| scope != Scope::Problems) {
        for ex in &lesson.exercises {
            let target = format!("{}#{}", lesson.summary.slug, ex.id);
            if filter.is_some_and(|f| !target.starts_with(f)) {
                continue;
            }
            for language in &ex.languages {
                let dir = solutions.join("exercises").join(&lesson.summary.slug);
                if let Some((name, ext)) = program_lang(language) {
                    if builder.is_none() {
                        skipped += 1;
                        continue;
                    }
                    cases.push(Case {
                        target: target.clone(),
                        language: name,
                        code: read(dir.join(format!("{}.{ext}", ex.id))),
                        form: Form::Program {
                            exercise: Box::new(ex.clone()),
                            starter: ex.starter.get(language).cloned().unwrap_or_default(),
                        },
                    });
                    continue;
                }
                let Some((name, _, ext)) = lang(language) else { continue };
                cases.push(Case {
                    target: target.clone(),
                    language: name,
                    code: read(dir.join(format!("{}.{ext}", ex.id))),
                    form: Form::Function {
                        entry: ex.entry.clone(),
                        tests: ex.tests.clone(),
                        time_limit_ms: ex.time_limit_ms,
                    },
                });
            }
        }
    }
    for p in curriculum.problems.iter().filter(|_| scope != Scope::Exercises) {
        if filter.is_some_and(|f| !p.slug.starts_with(f)) {
            continue;
        }
        for (language, sig) in &p.signatures {
            let Some((name, _, ext)) = lang(language) else { continue };
            let code = match name {
                "python" => python_fences(&p.solution),
                _ => read(solutions.join("problems").join(format!("{}.{ext}", p.slug))),
            };
            cases.push(Case {
                target: p.slug.clone(),
                language: name,
                code,
                form: Form::Function {
                    entry: sig.name.clone(),
                    tests: p.tests.clone(),
                    time_limit_ms: p.time_limit_ms,
                },
            });
        }
    }
    cases.sort_by(|a, b| (&a.target, a.language).cmp(&(&b.target, b.language)));

    let grader = Arc::new(grader.clone());
    let backends =
        builder.map(|b| Arc::new((BuildBackend::Local(b.clone()), GradingBackend::Local((*grader).clone()))));
    let results: Vec<Option<Finding>> = futures::stream::iter(cases)
        .map(|case| {
            let grader = grader.clone();
            let backends = backends.clone();
            async move {
                let Some(code) = case.code else {
                    return Some(Finding { target: case.target, language: case.language, failures: vec![] });
                };
                let (entry, tests, time_limit_ms) = match case.form {
                    Form::Function { entry, tests, time_limit_ms } => (entry, tests, time_limit_ms),
                    Form::Program { exercise, starter } => {
                        let (builder, grader) = &*backends.expect("program cases need a builder");
                        let mut failures = match programs::grade(builder, grader, &exercise, case.language, &code).await
                        {
                            Err(e) => vec![format!("grader error: {e}")],
                            Ok(v) if v.passed() => vec![],
                            Ok(v) => program_failures(case.language, &v),
                        };
                        match programs::grade(builder, grader, &exercise, case.language, &starter).await {
                            Err(e) => failures.push(format!("grader error on the starter: {e}")),
                            Ok(v) if v.passed() => failures.push("starter already passes".into()),
                            Ok(_) => {}
                        }
                        return (!failures.is_empty()).then_some(Finding {
                            target: case.target,
                            language: case.language,
                            failures,
                        });
                    }
                };
                let (_, language, _) = lang(case.language).expect("known language");
                let job = Job {
                    language,
                    code,
                    entry: entry.clone(),
                    cases: tests.iter().map(|t| t.args.clone()).collect(),
                    expected: expected(&tests),
                    time_limit: Duration::from_millis(u64::from(time_limit_ms)),
                };
                let failures = match grader.run(job).await {
                    Err(e) => vec![format!("grader error: {e}")],
                    Ok(outcome) => verdicts(&tests, &outcome)
                        .into_iter()
                        .filter(|v| !v.passed)
                        .map(|v| {
                            let t = &tests[v.index];
                            let got = outcome
                                .cases
                                .get(v.index)
                                .and_then(Option::as_ref)
                                .map_or_else(|| "no result".to_string(), |c| c.actual.to_string());
                            format!(
                                "test {}{}: expected {}, got {}{}",
                                v.index,
                                t.label.as_deref().map(|l| format!(" ({l})")).unwrap_or_default(),
                                t.expected,
                                got.chars().take(200).collect::<String>(),
                                v.error.map(|e| format!(" [{}]", e.lines().last().unwrap_or(""))).unwrap_or_default()
                            )
                        })
                        .collect(),
                };
                (!failures.is_empty()).then_some(Finding { target: case.target, language: case.language, failures })
            }
        })
        .buffer_unordered(parallel.max(1))
        .collect()
        .await;
    let graded = results.len();
    let mut findings: Vec<Finding> = results.into_iter().flatten().collect();
    findings.sort_by(|a, b| (&a.target, a.language).cmp(&(&b.target, b.language)));
    Report { graded, findings, skipped }
}
