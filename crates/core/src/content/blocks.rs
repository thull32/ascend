//! Special fenced blocks inside lesson Markdown.
//!
//! We deliberately reuse fenced code blocks (```` ```exercise ````) instead of
//! inventing a directive syntax: every Markdown editor and renderer already
//! understands fences, the raw file stays readable, and the frontend only has
//! to special-case the info string.
//!
//! Block schemas (YAML unless noted):
//!
//! ```` markdown
//! ```exercise
//! id: implement-stack
//! title: Implement a stack with O(1) min
//! prompt: |
//!   Markdown prompt shown above the editor.
//! languages: [python, javascript]
//! entry: MinStack            # function/class name the tests call
//! starter:
//!   python: |
//!     class MinStack: ...
//!   javascript: |
//!     class MinStack { ... }
//! tests:
//!   - args: [[1, 2, 3]]
//!     expected: 3
//! hints: ["Keep a second stack of running minimums."]
//! ```
//!
//! ```quiz
//! - q: What is the amortised cost of push on a dynamic array?
//!   options: ["O(1)", "O(log n)", "O(n)"]
//!   answer: 0
//!   explanation: Doubling means each element is copied O(1) times on average.
//! ```
//!
//! ```viz
//! {"type": "graph-bfs", "graph": {...}, "start": "A"}
//! ```
//! ````
//!
//! `viz` blocks are opaque JSON passed straight to the frontend's visualiser
//! registry (`web/src/viz`). The backend only validates that it parses.
use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::model::TestCase;

/// An exercise, in one of two forms (never both):
///
/// - **Function** (`python`, `javascript`, `typescript`): `entry` names what
///   the tests call and `tests` lists each call's arguments and expected
///   value. The browser runs it first; the server's grader decides.
/// - **Program** (`rust`, `go`): the learner edits one whole file, and
///   `test_file` is compiled with it; the server builds and runs each test
///   (see `services::programs`). `entry` is empty and `tests` is absent.
///   `test_names` is derived from the test file when the content loads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExerciseSpec {
    pub id: String,
    pub title: String,
    pub prompt: String,
    #[serde(default = "default_languages")]
    pub languages: Vec<String>,
    #[serde(default)]
    pub entry: String,
    pub starter: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub tests: Vec<TestCase>,
    /// Program form: the test file per language, shown read-only.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub test_file: BTreeMap<String, String>,
    /// Program form: each test file's tests in file order. Derived by the
    /// loader; an author cannot set it.
    #[serde(default, skip_deserializing, skip_serializing_if = "BTreeMap::is_empty")]
    pub test_names: BTreeMap<String, Vec<String>>,
    /// Program form: lints beyond the defaults for the learner's file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lints: Vec<String>,
    /// Program form: what the learner's file (comments removed) must not match.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbid: Vec<ForbidRule>,
    #[serde(default)]
    pub hints: Vec<String>,
    #[serde(default = "default_time_limit")]
    pub time_limit_ms: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForbidRule {
    /// A regular expression (the `regex` crate's syntax).
    pub pattern: String,
    /// What to tell the learner when it matches.
    pub message: String,
}

/// Languages of the function form.
pub const FUNCTION_LANGUAGES: [&str; 3] = ["python", "javascript", "typescript"];
/// Languages of the program form.
pub const PROGRAM_LANGUAGES: [&str; 2] = ["rust", "go"];
/// Program form: the per-test time limit's range, in ms.
pub const PROGRAM_TIME_LIMIT_MS: std::ops::RangeInclusive<u32> = 100..=10_000;

/// The builder's language for a program-form language name.
pub fn program_language(name: &str) -> Option<ascend_builder::Language> {
    match name {
        "rust" => Some(ascend_builder::Language::Rust),
        "go" => Some(ascend_builder::Language::Go),
        _ => None,
    }
}

impl ExerciseSpec {
    /// Whether this is a program exercise (Rust, Go).
    pub fn is_program(&self) -> bool {
        !self.test_file.is_empty()
    }
}

fn default_languages() -> Vec<String> {
    vec!["python".into(), "javascript".into()]
}
fn default_time_limit() -> u32 {
    3000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuizQuestion {
    pub q: String,
    pub options: Vec<String>,
    /// Index into `options`.
    pub answer: usize,
    #[serde(default)]
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuizSpec {
    pub questions: Vec<QuizQuestion>,
}

/// Public shape: what the client sees before answering.
#[derive(Debug, Clone, Serialize)]
pub struct QuizPublicQuestion {
    pub q: String,
    pub options: Vec<String>,
}

impl QuizSpec {
    pub fn public(&self) -> Vec<QuizPublicQuestion> {
        self.questions.iter().map(|q| QuizPublicQuestion { q: q.q.clone(), options: q.options.clone() }).collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BlockError {
    #[error("exercise block in {file}: {source}")]
    Exercise { file: String, source: serde_yaml_ng::Error },
    #[error("quiz block in {file}: {source}")]
    Quiz { file: String, source: serde_yaml_ng::Error },
    #[error("viz block in {file}: {source}")]
    Viz { file: String, source: serde_json::Error },
    #[error("{file}: more than one quiz block (merge them)")]
    MultipleQuizzes { file: String },
    #[error("{file}: {reason}")]
    Invalid { file: String, reason: String },
}

/// Everything extracted from one lesson body.
#[derive(Debug, Default)]
pub struct Extracted {
    pub exercises: Vec<ExerciseSpec>,
    pub quiz: Option<QuizSpec>,
    pub has_viz: bool,
    /// Body with quiz answers/explanations removed.
    pub public_body: String,
}

static FENCE: LazyLock<Regex> = LazyLock::new(|| {
    // Matches ```lang\n...\n``` (non-greedy, multiline). Info string may carry
    // attributes after the language, which we ignore.
    Regex::new(r"(?ms)^```(exercise|quiz|viz)[^\n]*\n(.*?)^```[ \t]*$").expect("static regex")
});

pub fn extract(file: &str, body: &str) -> Result<Extracted, BlockError> {
    let mut out = Extracted::default();
    let mut public = String::with_capacity(body.len());
    let mut last = 0;

    for cap in FENCE.captures_iter(body) {
        let whole = cap.get(0).expect("group 0");
        let kind = &cap[1];
        let inner = &cap[2];
        public.push_str(&body[last..whole.start()]);
        match kind {
            "exercise" => {
                let mut spec: ExerciseSpec = serde_yaml_ng::from_str(inner)
                    .map_err(|source| BlockError::Exercise { file: file.into(), source })?;
                validate_exercise(file, &mut spec)?;
                // Re-emit a normalised block so the frontend gets canonical JSON.
                public.push_str("```exercise\n");
                public.push_str(&serde_json::to_string(&spec).expect("serialisable"));
                public.push_str("\n```");
                out.exercises.push(spec);
            }
            "quiz" => {
                if out.quiz.is_some() {
                    return Err(BlockError::MultipleQuizzes { file: file.into() });
                }
                let questions: Vec<QuizQuestion> =
                    serde_yaml_ng::from_str(inner).map_err(|source| BlockError::Quiz { file: file.into(), source })?;
                validate_quiz(file, &questions)?;
                let spec = QuizSpec { questions };
                public.push_str("```quiz\n");
                public.push_str(&serde_json::to_string(&spec.public()).expect("serialisable"));
                public.push_str("\n```");
                out.quiz = Some(spec);
            }
            "viz" => {
                let value: serde_json::Value =
                    serde_json::from_str(inner).map_err(|source| BlockError::Viz { file: file.into(), source })?;
                public.push_str("```viz\n");
                public.push_str(&serde_json::to_string(&value).expect("serialisable"));
                public.push_str("\n```");
                out.has_viz = true;
            }
            _ => unreachable!("regex only matches known kinds"),
        }
        last = whole.end();
    }
    public.push_str(&body[last..]);
    out.public_body = public;
    Ok(out)
}

fn invalid(file: &str, reason: String) -> BlockError {
    BlockError::Invalid { file: file.into(), reason }
}

fn validate_quiz(file: &str, questions: &[QuizQuestion]) -> Result<(), BlockError> {
    if questions.is_empty() {
        return Err(invalid(file, "quiz block has no questions".into()));
    }
    for (i, q) in questions.iter().enumerate() {
        if q.options.len() < 2 {
            return Err(invalid(file, format!("quiz question {} needs at least two options", i + 1)));
        }
        if q.answer >= q.options.len() {
            return Err(invalid(file, format!("quiz question {} answer index {} is out of range", i + 1, q.answer)));
        }
        let mut seen = std::collections::HashSet::new();
        if !q.options.iter().all(|o| seen.insert(o.trim())) {
            return Err(invalid(file, format!("quiz question {} has duplicate options", i + 1)));
        }
    }
    Ok(())
}

fn validate_exercise(file: &str, spec: &mut ExerciseSpec) -> Result<(), BlockError> {
    let id = spec.id.clone();
    let fail = |reason: String| invalid(file, format!("exercise {id}: {reason}"));
    if spec.languages.is_empty() {
        return Err(fail("no languages".into()));
    }
    if let Some(l) = spec
        .languages
        .iter()
        .find(|l| !FUNCTION_LANGUAGES.contains(&l.as_str()) && !PROGRAM_LANGUAGES.contains(&l.as_str()))
    {
        return Err(fail(format!(
            "unknown language {l} (use {} or {})",
            FUNCTION_LANGUAGES.join(", "),
            PROGRAM_LANGUAGES.join(", ")
        )));
    }
    let (program, function): (Vec<&String>, Vec<&String>) =
        spec.languages.iter().partition(|l| PROGRAM_LANGUAGES.contains(&l.as_str()));
    if let (Some(p), Some(f)) = (program.first(), function.first()) {
        return Err(fail(format!(
            "mixes {f} and {p}: an exercise is either the function form (python, javascript, typescript: `entry` and `tests`) or the program form (rust, go: `test_file`)"
        )));
    }
    if let Some(lang) = spec.languages.iter().find(|l| !spec.starter.contains_key(*l)) {
        return Err(fail(format!("language {lang} has no starter code")));
    }
    if program.is_empty() {
        let extra = [
            (!spec.test_file.is_empty(), "test_file"),
            (!spec.lints.is_empty(), "lints"),
            (!spec.forbid.is_empty(), "forbid"),
        ];
        if let Some((_, field)) = extra.iter().find(|(present, _)| *present) {
            return Err(fail(format!(
                "`{field}` belongs to the program form (rust, go), not to {}",
                spec.languages.join(", ")
            )));
        }
        if spec.entry.trim().is_empty() {
            return Err(fail("empty entry".into()));
        }
        if spec.tests.is_empty() {
            return Err(fail("no tests".into()));
        }
        return Ok(());
    }
    validate_program(spec).map_err(fail)
}

/// The program form, checked as far as it can be without a compiler (the
/// reference solutions, graded in CI, check the rest).
fn validate_program(spec: &mut ExerciseSpec) -> Result<(), String> {
    if !spec.entry.trim().is_empty() || !spec.tests.is_empty() {
        return Err("`entry` and `tests` belong to the function form; a rust or go exercise has a `test_file`".into());
    }
    if let Some(lang) = spec.test_file.keys().find(|l| !spec.languages.contains(l)) {
        return Err(format!("`test_file` has {lang}, which is not in `languages`"));
    }
    if !PROGRAM_TIME_LIMIT_MS.contains(&spec.time_limit_ms) {
        return Err(format!(
            "time_limit_ms {} is outside {} to {}",
            spec.time_limit_ms,
            PROGRAM_TIME_LIMIT_MS.start(),
            PROGRAM_TIME_LIMIT_MS.end()
        ));
    }
    let mut names = BTreeMap::new();
    for lang_name in &spec.languages {
        let lang = program_language(lang_name).expect("a program language");
        let tests = spec.test_file.get(lang_name).ok_or_else(|| format!("language {lang_name} has no test_file"))?;
        let starter = &spec.starter[lang_name];
        for (what, text) in [("starter", starter), ("test_file", tests)] {
            if text.len() > ascend_builder::MAX_FILE_BYTES {
                return Err(format!(
                    "the {lang_name} {what} is {} KiB; the limit is {} KiB",
                    text.len().div_ceil(1024),
                    ascend_builder::MAX_FILE_BYTES / 1024
                ));
            }
        }
        let found = super::source::test_names(tests, lang).map_err(|e| format!("{lang_name} test_file: {e}"))?;
        names.insert(lang_name.clone(), found);
        if let Some(lint) = spec.lints.iter().find(|l| !valid_lint(lang, l)) {
            return Err(match lang {
                ascend_builder::Language::Rust => {
                    format!("`{lint}` is not a Rust lint name (expected one like `clippy::unwrap_used`)")
                }
                ascend_builder::Language::Go => {
                    format!("`{lint}` is not a staticcheck check id (expected one like `SA4006` or `ST1003`)")
                }
            });
        }
    }
    for (i, rule) in spec.forbid.iter().enumerate() {
        if rule.pattern.trim().is_empty() || rule.message.trim().is_empty() {
            return Err(format!("forbid rule {} needs a pattern and a message", i + 1));
        }
        Regex::new(&rule.pattern).map_err(|e| format!("forbid rule {}: {e}", i + 1))?;
    }
    spec.test_names = names;
    Ok(())
}

/// Whether `name` looks like a lint the builder can apply: a rustc or
/// clippy lint (`unused_results`, `clippy::unwrap_used`), or a staticcheck
/// check id (`SA4006`, `ST1003`, `SA4*`). The builder checks the same shape
/// and reports a mismatch as the exercise's fault, so it is refused here.
fn valid_lint(lang: ascend_builder::Language, name: &str) -> bool {
    static RUST_LINT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:[a-z][a-z0-9_]*::)?[a-z][a-z0-9_]*$").expect("static regex"));
    static GO_CHECK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^-?[A-Z]{1,3}[0-9*]{1,5}$").expect("static regex"));
    match lang {
        ascend_builder::Language::Rust => RUST_LINT.is_match(name),
        ascend_builder::Language::Go => GO_CHECK.is_match(name),
    }
}

static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").expect("static regex"));

/// A code span; its contents render verbatim.
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]*)`").expect("static regex"));
/// Underscore emphasis only counts when the delimiters are not inside a word
/// (CommonMark's flanking rule), so `snake_case` and an unclosed
/// `__consumer_offsets` stay literal while `__strong__` and `_em_` do not.
static UNDERSCORE_EMPHASIS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|[^\p{L}\p{N}_])(__|_)(\S(?:.*?\S)?)(?:__|_)($|[^\p{L}\p{N}_])").expect("static regex")
});

/// Heading text as the browser renders it: link targets, emphasis delimiters
/// and code backticks removed, code-span contents kept verbatim. Inline maths
/// keeps its TeX source, which is also what `rehype-slug` sees (it runs
/// before KaTeX).
pub fn plain_heading_text(raw: &str) -> String {
    let no_links = LINK.replace_all(raw, "$1");
    let mut out = String::new();
    let mut last = 0;
    for m in CODE_SPAN.captures_iter(&no_links) {
        let whole = m.get(0).expect("group 0");
        out.push_str(&strip_emphasis(&no_links[last..whole.start()]));
        out.push_str(&m[1]);
        last = whole.end();
    }
    out.push_str(&strip_emphasis(&no_links[last..]));
    out.trim().to_string()
}

fn strip_emphasis(text: &str) -> String {
    // Asterisks are emphasis wherever they pair up and are rare as literal
    // heading text; `$` delimits maths.
    let text = text.replace(['*', '$'], "");
    // Apply until stable: one pass cannot see matches that share a boundary.
    let mut current = text;
    loop {
        let next = UNDERSCORE_EMPHASIS.replace_all(&current, "$1$3$4").into_owned();
        if next == current {
            return next;
        }
        current = next;
    }
}

/// Extract h2/h3 headings for a table of contents. Ids are generated exactly
/// as the frontend's `rehype-slug` (github-slugger) does, including `-1`,
/// `-2` suffixes for duplicates counted across *all* heading levels, so every
/// table-of-contents link lands on its heading.
pub fn headings(body: &str) -> Vec<super::model::Heading> {
    let mut in_fence = false;
    let mut slugger = Slugger::default();
    let mut out = Vec::new();
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(cap) = ANY_HEADING.captures(line) {
            let level = cap[1].len() as u8;
            let text = plain_heading_text(&cap[2]);
            let id = slugger.slug(&text);
            if level == 2 || level == 3 {
                out.push(super::model::Heading { level, id, text });
            }
        }
    }
    out
}

static ANY_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.+?)\s*#*\s*$").expect("static regex"));

/// github-slugger's algorithm: lowercase, drop punctuation and symbols (keep
/// letters, numbers, `-`, `_` and spaces), turn each space into `-`, and
/// de-duplicate within one document by appending `-1`, `-2`, ...
#[derive(Default)]
pub struct Slugger {
    seen: std::collections::HashMap<String, usize>,
}

impl Slugger {
    pub fn slug(&mut self, text: &str) -> String {
        let base = slugify(text);
        let mut result = base.clone();
        while self.seen.contains_key(&result) {
            let n = self.seen.entry(base.clone()).or_insert(0);
            *n += 1;
            result = format!("{base}-{n}");
        }
        self.seen.insert(result.clone(), 0);
        result
    }
}

/// Characters github-slugger removes: everything except alphabetic
/// characters, combining marks, decimal digits, connector punctuation
/// (`_`, `‿`), spaces and hyphens. Superscripts, fractions and emoji go.
static SLUG_STRIP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{Alphabetic}\p{M}\p{Nd}\p{Pc} -]").expect("static regex"));

/// One slug without de-duplication (see [`Slugger`] for documents), exactly
/// as github-slugger computes it: lowercase, strip, then spaces to hyphens.
pub fn slugify(text: &str) -> String {
    SLUG_STRIP.replace_all(&text.to_lowercase(), "").replace(' ', "-")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values were produced by github-slugger 2.0.0 itself (the
    /// library `rehype-slug` uses in the browser), so a mismatch here is a
    /// table-of-contents link that goes nowhere.
    #[test]
    fn slugs_match_github_slugger_on_unicode_edge_cases() {
        let cases = [
            ("Pivot choice and the O(n²) adversary", "pivot-choice-and-the-on-adversary"),
            ("Why the height is at most 2 log₂(n + 1)", "why-the-height-is-at-most-2-logn--1"),
            ("µs and ªb", "µs-and-ªb"),
            ("snake_case and a‿b", "snake_case-and-a‿b"),
            ("Chapter Ⅻ", "chapter-ⅻ"),
            ("Digits ٣٤ and ５", "digits-٣٤-and-５"),
            ("Café résumé", "café-résumé"),
            ("Emoji 🚀 rocket", "emoji--rocket"),
            ("½ and ¼", "-and-"),
            ("C++ & C#", "c--c"),
            ("x³ + y³", "x--y"),
            ("tab\there", "tabhere"),
            ("A — B – C", "a--b--c"),
            ("λ-calculus", "λ-calculus"),
            ("__init__", "__init__"),
        ];
        for (input, expected) in cases {
            assert_eq!(slugify(input), expected, "slug of {input:?}");
        }
    }

    fn quiz(yaml: &str) -> Result<Extracted, BlockError> {
        extract("t.md", &format!("```quiz\n{yaml}```\n"))
    }

    #[test]
    fn malformed_quizzes_fail_the_build() {
        let reason = |r: Result<Extracted, BlockError>| match r {
            Err(BlockError::Invalid { reason, .. }) => reason,
            other => panic!("expected Invalid, got {other:?}"),
        };
        assert!(reason(quiz("- q: A?\n  options: [x, y]\n  answer: 2\n")).contains("out of range"));
        assert!(reason(quiz("- q: A?\n  options: [x]\n  answer: 0\n")).contains("two options"));
        assert!(reason(quiz("- q: A?\n  options: [x, ' x']\n  answer: 0\n")).contains("duplicate"));
        assert!(reason(quiz("[]\n")).contains("no questions"));
        // A misspelt key is an error, not a silently missing explanation.
        assert!(matches!(
            quiz("- q: A?\n  options: [x, y]\n  answer: 0\n  explaination: typo\n"),
            Err(BlockError::Quiz { .. })
        ));
    }

    #[test]
    fn exercises_need_a_starter_for_every_language() {
        let body = "```exercise\nid: e\ntitle: T\nprompt: P\nentry: f\nstarter:\n  python: 'def f(): pass'\ntests:\n  - args: []\n    expected: 1\n```\n";
        match extract("t.md", body) {
            Err(BlockError::Invalid { reason, .. }) => assert!(reason.contains("javascript"), "{reason}"),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    /// A Rust program exercise, with `extra` YAML lines appended.
    fn rust_exercise(extra: &str) -> String {
        format!(
            "```exercise\nid: wrap\ntitle: Wrap\nprompt: P\nlanguages: [rust]\nstarter:\n  rust: |\n    pub fn add(a: i32, b: i32) -> i32 {{ a - b }}\ntest_file:\n  rust: |\n    use exercise::*;\n\n    #[test]\n    fn adds() {{\n        assert_eq!(add(1, 2), 3);\n    }}\n\n    #[tokio::test]\n    async fn adds_zero() {{\n        assert_eq!(add(0, 0), 0);\n    }}\n{extra}```\n"
        )
    }

    fn rejection(body: &str) -> String {
        match extract("t.md", body) {
            Err(BlockError::Invalid { file, reason }) => {
                assert_eq!(file, "t.md");
                reason
            }
            Err(BlockError::Exercise { source, .. }) => format!("yaml: {source}"),
            other => panic!("expected a rejection, got {other:?}"),
        }
    }

    #[test]
    fn program_exercises_load_with_their_test_names() {
        let body = rust_exercise(
            "lints: [clippy::unwrap_used]\nforbid:\n  - pattern: '\\.clone\\(\\)'\n    message: Borrow instead.\ntime_limit_ms: 2000\n",
        );
        let ex = extract("t.md", &body).unwrap();
        let spec = &ex.exercises[0];
        assert!(spec.is_program());
        assert_eq!(spec.test_names["rust"], ["adds", "adds_zero"]);
        let json_text = ex.public_body.trim_start_matches("```exercise\n").trim_end_matches("\n```\n");
        let json: serde_json::Value = serde_json::from_str(json_text).unwrap();
        assert_eq!(json["entry"], "");
        assert_eq!(json["tests"], serde_json::json!([]));
        assert_eq!(json["test_names"], serde_json::json!({"rust": ["adds", "adds_zero"]}));
        assert!(json["test_file"]["rust"].as_str().unwrap().contains("fn adds()"));
        assert_eq!(json["lints"], serde_json::json!(["clippy::unwrap_used"]));
        assert_eq!(json["forbid"], serde_json::json!([{"pattern": "\\.clone\\(\\)", "message": "Borrow instead."}]));
        assert_eq!(json["time_limit_ms"], 2000);

        // Go, in a block scalar indented with spaces then tabs, as gofmt writes it.
        let go = "```exercise\nid: g\ntitle: G\nprompt: P\nlanguages: [go]\nstarter:\n  go: |\n    package exercise\n\n    func Add(a, b int) int {\n    \treturn a - b\n    }\ntest_file:\n  go: |\n    package exercise\n\n    import \"testing\"\n\n    func TestAdd(t *testing.T) {\n    \tif got := Add(1, 2); got != 3 {\n    \t\tt.Errorf(\"Add(1, 2) = %d, want 3\", got)\n    \t}\n    }\nlints: [SA4006, ST1003]\n```\n";
        let ex = extract("t.md", go).unwrap();
        assert_eq!(ex.exercises[0].test_names["go"], ["TestAdd"]);
        assert!(ex.exercises[0].starter["go"].contains("\treturn a - b"));
    }

    #[test]
    fn function_exercises_keep_their_public_json() {
        let body = "```exercise\nid: e1\ntitle: T\nprompt: P\nlanguages: [python]\nentry: f\nstarter:\n  python: 'def f(): pass'\ntests:\n  - args: [1]\n    expected: 2\n```\n";
        let ex = extract("t.md", body).unwrap();
        let json_text = ex.public_body.trim_start_matches("```exercise\n").trim_end_matches("\n```\n");
        let json: serde_json::Value = serde_json::from_str(json_text).unwrap();
        let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["id", "title", "prompt", "languages", "entry", "starter", "tests", "hints", "time_limit_ms"]);
        assert!(!ex.exercises[0].is_program());
    }

    #[test]
    fn malformed_program_exercises_fail_the_build() {
        let function = "entry: f\nstarter:\n  python: 'def f(): pass'\ntests:\n  - args: []\n    expected: 1\n";
        let cases = [
            (rust_exercise("entry: add\n"), "`entry` and `tests` belong to the function form"),
            (rust_exercise("tests:\n  - args: []\n    expected: 1\n"), "`entry` and `tests` belong to the function form"),
            (rust_exercise("lints: [Clippy::Nope]\n"), "not a Rust lint name"),
            (rust_exercise("lints: ['-D warnings']\n"), "not a Rust lint name"),
            (rust_exercise("forbid:\n  - pattern: '('\n    message: M\n"), "forbid rule 1"),
            (rust_exercise("forbid:\n  - pattern: 'x'\n    message: ''\n"), "needs a pattern and a message"),
            (rust_exercise("time_limit_ms: 50\n"), "time_limit_ms 50 is outside 100 to 10000"),
            (rust_exercise("time_limit_ms: 60000\n"), "outside"),
            (rust_exercise("test_names:\n  rust: [x]\n"), "yaml: unknown field `test_names`"),
            (rust_exercise("forbid:\n  - pattern: x\n    message: M\n    extra: 1\n"), "yaml: "),
            (
                "```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [rust]\nstarter:\n  rust: x\n```\n".into(),
                "language rust has no test_file",
            ),
            (
                "```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [rust]\nstarter:\n  rust: x\ntest_file:\n  rust: 'fn helper() {}'\n```\n".into(),
                "rust test_file: the test file has no tests",
            ),
            (
                "```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [rust]\nstarter:\n  rust: x\ntest_file:\n  rust: \"#[test]\\nfn t() {}\"\n  go: x\n```\n".into(),
                "`test_file` has go, which is not in `languages`",
            ),
            (
                "```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [go]\nstarter:\n  go: x\ntest_file:\n  go: \"func TestA(t *testing.T) {}\\n\"\nlints: [clippy::unwrap_used]\n```\n".into(),
                "not a staticcheck check id",
            ),
            (
                format!("```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [python, rust]\n{function}```\n"),
                "mixes python and rust",
            ),
            (format!("```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [cobol]\n{function}```\n"), "unknown language cobol"),
            (format!("```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: []\n{function}```\n"), "no languages"),
            (
                format!("```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [python]\n{function}lints: [x]\n```\n"),
                "`lints` belongs to the program form",
            ),
            (
                format!("```exercise\nid: e\ntitle: T\nprompt: P\nlanguages: [python]\n{function}test_file:\n  python: x\n```\n"),
                "`test_file` belongs to the program form",
            ),
        ];
        for (body, want) in cases {
            let reason = rejection(&body);
            assert!(reason.contains(want), "want {want:?}, got {reason:?}");
            if !want.starts_with("yaml") {
                assert!(reason.starts_with("exercise "), "names the exercise: {reason}");
            }
        }
        // Each file at most 64 KiB.
        let big = format!("    // {}\n", "x".repeat(70 << 10));
        let body = rust_exercise("").replace("    pub fn add", &format!("{big}    pub fn add"));
        assert!(rejection(&body).contains("the rust starter is 71 KiB; the limit is 64 KiB"), "{}", rejection(&body));
    }

    #[test]
    fn strips_quiz_answers_and_keeps_exercises() {
        let body = "# Hi\n\ntext\n\n```quiz\n- q: A?\n  options: [x, y]\n  answer: 1\n  explanation: because\n```\n\n```exercise\nid: e1\ntitle: T\nprompt: P\nlanguages: [python]\nentry: f\nstarter:\n  python: 'def f(): pass'\ntests:\n  - args: [1]\n    expected: 2\n```\nend\n";
        let ex = extract("t.md", body).unwrap();
        assert_eq!(ex.exercises.len(), 1);
        assert!(ex.quiz.is_some());
        assert!(!ex.public_body.contains("because"));
        assert!(ex.public_body.contains("\"q\":\"A?\""));
        assert!(ex.public_body.ends_with("end\n"));
    }

    #[test]
    fn heading_ids_match_github_slugger() {
        let h = headings("## Big-O: the intuition\n```\n## not a heading\n```\n### Sub heading!");
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].id, "big-o-the-intuition");
        assert_eq!(h[1].id, "sub-heading");
        // Cases where the old slugifier disagreed with the browser.
        assert_eq!(slugify("Why O(1) is a lie"), "why-o1-is-a-lie");
        assert_eq!(slugify("TCP vs. UDP: which?"), "tcp-vs-udp-which");
        assert_eq!(slugify("Two  spaces"), "two--spaces");
        assert_eq!(slugify("snake_case & more"), "snake_case--more");
        assert_eq!(slugify("Déjà vu"), "déjà-vu");
    }

    #[test]
    fn emphasis_is_stripped_only_where_markdown_renders_it() {
        // Expected ids verified in the browser by the site crawl.
        assert_eq!(
            slugify(&plain_heading_text("Consumer groups, rebalances and __consumer_offsets")),
            "consumer-groups-rebalances-and-__consumer_offsets"
        );
        assert_eq!(plain_heading_text("The **bold** and __strong__ words"), "The bold and strong words");
        assert_eq!(plain_heading_text("An _emphasised_ word"), "An emphasised word");
        assert_eq!(plain_heading_text("`__init__` is special"), "__init__ is special");
        assert_eq!(plain_heading_text("snake_case_name stays"), "snake_case_name stays");
        assert_eq!(plain_heading_text("[Linked `code`](/x) here"), "Linked code here");
    }

    #[test]
    fn heading_text_is_rendered_text_and_duplicates_are_numbered() {
        let body = "# Title\n## The `Vec` type\n## [Two Sum](/practice/two-sum)\n## Summary\n#### Summary\n### Summary";
        let h = headings(body);
        assert_eq!(h[0].text, "The Vec type");
        assert_eq!(h[0].id, "the-vec-type");
        assert_eq!(h[1].id, "two-sum");
        assert_eq!(h[2].id, "summary");
        // The h4 takes "summary-1" even though it is not in the TOC.
        assert_eq!(h[3].id, "summary-2");
    }
}
