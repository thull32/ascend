//! Finding where a learner switched the judge's lints off.
//!
//! An exercise is judged by its warnings, so the learner's file may not
//! silence them: an `allow` or `expect` attribute in Rust (outer or inner,
//! through `cfg_attr`, or built by the learner's own `macro_rules!`), or a
//! staticcheck `//lint:ignore` or `//lint:file-ignore` directive in Go. Each is
//! reported as a warning with the code [`CODE`], which fails the lint check
//! like any other warning.
//!
//! Rust is judged with `-W` (as in any real project), so `allow`s that a
//! macro's author put inside its expansion (`tokio::select!`, serde's and
//! thiserror's derives) keep working. The learner's own are found by the
//! compiler: a second, check-only run forbids the same lints (`-F`), which
//! makes every `allow` or `expect` of one of them a conflict that rustc reports
//! with its exact place (E0453, or `forbidden_lint_groups` when a group is
//! involved). The conflicts that are the learner's are those located in the
//! learner's file and reached only through macros defined there; the ones in
//! a dependency's macro or derive are not.
use serde::Deserialize;

use crate::{Diagnostic, DiagnosticFile, Severity};

/// The code of a diagnostic reporting a lint-silencing attribute or directive.
pub const CODE: &str = "lint_silenced";

#[derive(Deserialize)]
struct Message {
    message: String,
    code: Option<Code>,
    #[serde(default)]
    spans: Vec<Span>,
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

#[derive(Deserialize)]
struct Span {
    file_name: String,
    line_start: u32,
    line_end: u32,
    column_start: u32,
    column_end: u32,
    is_primary: bool,
    expansion: Option<Box<Expansion>>,
}

#[derive(Deserialize)]
struct Expansion {
    span: Span,
    def_site_span: Option<Span>,
}

/// The learner's lint-silencing attributes, from the stderr of the
/// check-only run that forbids the judged lints. `path` is the learner's file
/// as the compiler names it; `source` is its text, for the rendered snippet.
pub(crate) fn rust(stderr: &str, path: &str, source: &str) -> Vec<Diagnostic> {
    let mut found: Vec<Diagnostic> = Vec::new();
    for line in stderr.lines().filter(|l| l.starts_with('{')) {
        let Ok(m) = serde_json::from_str::<Message>(line) else { continue };
        let conflict = m.code.as_ref().is_some_and(|c| c.code == "E0453" || c.code == "forbidden_lint_groups");
        // "allow(unused) incompatible with previous forbid": what the
        // learner wrote, as rustc spells it back. `warn(...)` and `deny(...)`
        // switch nothing off.
        let Some(attribute) = m.message.split_once(" incompatible with").map(|(a, _)| a) else { continue };
        if !conflict || !(attribute.starts_with("allow(") || attribute.starts_with("expect(")) {
            continue;
        }
        let Some(span) = m.spans.iter().find(|s| s.is_primary) else { continue };
        if !learner_written(span, path) {
            continue;
        }
        let (line, column) = (span.line_start, span.column_start);
        if found.iter().any(|d| d.line == line && d.column == column) {
            continue;
        }
        let message = format!(
            "This exercise judges your code by its warnings: remove `{attribute}`, which switches some of them off."
        );
        let (end_line, end_column) = (span.line_end, span.column_end);
        let rendered = render(&message, path, source, line, column, end_line, end_column);
        found.push(Diagnostic {
            severity: Severity::Warning,
            file: DiagnosticFile::Source,
            line,
            column,
            end_line,
            end_column,
            code: Some(CODE.into()),
            message,
            rendered,
        });
    }
    found
}

/// In the learner's file, and every macro it was expanded through defined
/// there too: an attribute a dependency's macro or derive generates is
/// located at the learner's call (a derive's output points at the
/// `#[derive]`), but its expansion is defined elsewhere.
fn learner_written(span: &Span, path: &str) -> bool {
    if span.file_name != path {
        return false;
    }
    let mut expansion = span.expansion.as_deref();
    while let Some(e) = expansion {
        if e.def_site_span.as_ref().is_none_or(|d| d.file_name != path) {
            return false;
        }
        expansion = e.span.expansion.as_deref();
    }
    true
}

/// The Go directives that make staticcheck drop findings, in the learner's
/// file: line comments that start `//lint:ignore` or `//lint:file-ignore`
/// (staticcheck reads no other form). `go vet` has no such directives, and
/// `//nolint` is golangci-lint's, which neither tool reads.
pub(crate) fn go(source: &str, path: &str) -> Vec<Diagnostic> {
    go_comments(source)
        .into_iter()
        .filter_map(|(line, column, text)| {
            let command = text.strip_prefix("//lint:")?.split_whitespace().next()?;
            (command == "ignore" || command == "file-ignore").then(|| (line, column, command.to_string()))
        })
        .map(|(line, column, command)| {
            let message = format!(
                "This exercise judges your code by its warnings: remove the `//lint:{command}` directive, which hides staticcheck's findings."
            );
            let end_column = column + 7 + u32::try_from(command.len()).unwrap_or(0);
            Diagnostic {
                severity: Severity::Warning,
                file: DiagnosticFile::Source,
                line,
                column,
                end_line: line,
                end_column,
                code: Some(CODE.into()),
                rendered: render(&message, path, source, line, column, line, end_column),
                message,
            }
        })
        .collect()
}

/// Go's `//` comments with their 1-based line and column (in characters),
/// skipping what only looks like one: inside strings, raw strings, runes and
/// `/* */` comments.
fn go_comments(source: &str) -> Vec<(u32, u32, String)> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line, mut column) = (0, 1u32, 1u32);
    let step = |i: &mut usize, line: &mut u32, column: &mut u32| {
        if chars[*i] == '\n' {
            *line += 1;
            *column = 1;
        } else {
            *column += 1;
        }
        *i += 1;
    };
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                let (at_line, at_column) = (line, column);
                let mut text = String::new();
                while i < chars.len() && chars[i] != '\n' {
                    text.push(chars[i]);
                    step(&mut i, &mut line, &mut column);
                }
                out.push((at_line, at_column, text));
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                step(&mut i, &mut line, &mut column);
                step(&mut i, &mut line, &mut column);
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    step(&mut i, &mut line, &mut column);
                }
                for _ in 0..2 {
                    if i < chars.len() {
                        step(&mut i, &mut line, &mut column);
                    }
                }
            }
            quote @ ('"' | '\'' | '`') => {
                step(&mut i, &mut line, &mut column);
                while i < chars.len() && chars[i] != quote {
                    // Escapes in interpreted strings and runes; a newline
                    // ends an unterminated one.
                    if quote != '`' && chars[i] == '\\' && i + 1 < chars.len() {
                        step(&mut i, &mut line, &mut column);
                    } else if quote != '`' && chars[i] == '\n' {
                        break;
                    }
                    step(&mut i, &mut line, &mut column);
                }
                if i < chars.len() {
                    step(&mut i, &mut line, &mut column);
                }
            }
            _ => step(&mut i, &mut line, &mut column),
        }
    }
    out
}

/// A compiler-style rendering: the message, the place, the line, a marker.
fn render(message: &str, path: &str, source: &str, line: u32, column: u32, end_line: u32, end_column: u32) -> String {
    let text = source.lines().nth(line.saturating_sub(1) as usize).unwrap_or("");
    let width = if end_line == line { end_column.saturating_sub(column).max(1) } else { 1 };
    let gutter = " ".repeat(line.to_string().len());
    let pad: String =
        text.chars().take(column.saturating_sub(1) as usize).map(|c| if c == '\t' { '\t' } else { ' ' }).collect();
    format!(
        "warning: {message}\n{gutter}--> {path}:{line}:{column}\n{gutter} |\n{line} | {text}\n{gutter} | {pad}{}",
        "^".repeat(width as usize)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(file: &str, line: u32, column: u32, expansion: &str) -> String {
        format!(
            r#"{{"file_name":"{file}","byte_start":0,"byte_end":1,"line_start":{line},"line_end":{line},"column_start":{column},"column_end":{},"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":{expansion}}}"#,
            column + 6
        )
    }

    fn expansion(call: &str, def_file: &str, name: &str) -> String {
        format!(
            r#"{{"span":{call},"macro_decl_name":"{name}","def_site_span":{}}}"#,
            span(def_file, 1, 1, "null").replace(r#""is_primary":true"#, r#""is_primary":false"#)
        )
    }

    fn conflict(code: &str, message: &str, primary: &str) -> String {
        format!(
            r#"{{"$message_type":"diagnostic","message":"{message}","code":{{"code":"{code}","explanation":null}},"level":"warning","spans":[{primary}],"children":[],"rendered":""}}"#
        )
    }

    /// Shapes captured from clippy-driver 1.98.1 with `-F warnings -F
    /// clippy::all -F unused -F nonstandard_style` (trimmed).
    #[test]
    fn learner_written_conflicts_are_reported_once_and_dependencies_are_not() {
        let source = "#![allow(unused)]\nmacro_rules! q { ($a:ident) => { #[$a(dead_code)] fn g() {} }; }\nq!(allow);\n#[derive(serde::Deserialize)]\npub struct S;\n";
        let local = expansion(&span("src/lib.rs", 3, 1, "null"), "src/lib.rs", "q!");
        let derive = expansion(
            &span("src/lib.rs", 4, 10, "null"),
            "/r/serde_derive-1.0.230/src/lib.rs",
            "#[derive(serde::Deserialize)]",
        );
        let tokio =
            expansion(&span("src/lib.rs", 9, 9, "null"), "tokio-1.54.2/src/macros/select.rs", "$crate::select!");
        let stderr = [
            conflict("forbidden_lint_groups", "allow(unused) incompatible with previous forbid", &span("src/lib.rs", 1, 10, "null")),
            // The same attribute again, for another lint of the group.
            conflict("forbidden_lint_groups", "allow(unused) incompatible with previous forbid", &span("src/lib.rs", 1, 10, "null")),
            conflict("forbidden_lint_groups", "allow(dead_code) incompatible with previous forbid", &span("src/lib.rs", 2, 38, &local)),
            conflict("E0453", "expect(clippy::unwrap_used) incompatible with previous forbid", &span("src/lib.rs", 5, 10, "null")),
            // Raising a level is not silencing.
            conflict("forbidden_lint_groups", "warn(clippy::all) incompatible with previous forbid", &span("src/lib.rs", 6, 9, "null")),
            // A derive's own allow points at the learner's `#[derive]`.
            conflict("forbidden_lint_groups", "allow(non_upper_case_globals) incompatible with previous forbid", &span("src/lib.rs", 4, 17, &derive)),
            conflict("forbidden_lint_groups", "allow(unused_variables) incompatible with previous forbid", &span("tokio-1.54.2/src/macros/select.rs", 725, 41, &tokio)),
            r#"{"$message_type":"diagnostic","message":"unused variable: `x`","code":{"code":"unused_variables","explanation":null},"level":"error","spans":[],"children":[],"rendered":""}"#.into(),
            "not json".into(),
        ]
        .join("\n");
        let found = rust(&stderr, "src/lib.rs", source);
        let at: Vec<_> = found.iter().map(|d| (d.line, d.column, d.message.split('`').nth(1).unwrap())).collect();
        assert_eq!(at, [(1, 10, "allow(unused)"), (2, 38, "allow(dead_code)"), (5, 10, "expect(clippy::unwrap_used)")]);
        let d = &found[0];
        assert_eq!((d.severity, d.file, d.code.as_deref()), (Severity::Warning, DiagnosticFile::Source, Some(CODE)));
        assert_eq!(
            d.message,
            "This exercise judges your code by its warnings: remove `allow(unused)`, which switches some of them off."
        );
        assert!(
            d.rendered.contains("--> src/lib.rs:1:10\n  |\n1 | #![allow(unused)]\n  |          ^^^^^^"),
            "{}",
            d.rendered
        );
    }

    #[test]
    fn go_directives_in_comments_only() {
        let source = "//lint:file-ignore SA4018 whole file\npackage exercise\n\n// lint:ignore SA1 a space: not a directive\n/* //lint:ignore SA2 in a block comment */\nvar s = \"//lint:ignore SA3 in a string\"\nvar r = `\n//lint:ignore SA4 in a raw string\n`\nvar c = '/'\n\nfunc F() int {\n\tx := 2\n\t//lint:ignore SA4018 I know\n\tx = x // nolint is not read by either tool\n\treturn x //lint:ignore SA4006 trailing\n}\n";
        let found = go(source, "exercise.go");
        let at: Vec<_> = found.iter().map(|d| (d.line, d.column)).collect();
        assert_eq!(at, [(1, 1), (14, 2), (16, 11)]);
        assert!(found[0].message.contains("`//lint:file-ignore`") && found[1].message.contains("`//lint:ignore`"));
        assert!(
            found[1].rendered.contains("14 | \t//lint:ignore SA4018 I know\n   | \t^^^^^^^^^^^^^"),
            "{}",
            found[1].rendered
        );
        assert!(found.iter().all(|d| d.code.as_deref() == Some(CODE) && d.severity == Severity::Warning));
    }
}
