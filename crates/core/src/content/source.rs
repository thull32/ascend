//! Reading Rust and Go source without a compiler: enough lexing to tell code
//! from comments and from string, character and raw-string literals.
//!
//! Two uses. A program exercise's `forbid` rules match the learner's file
//! with comments removed ([`strip_comments`]), so a rule against `.clone()`
//! is not tripped by a comment that mentions it, while a string that
//! contains `//` is left whole. And the loader derives the names of an
//! exercise's tests from its test file ([`test_names`]), which needs code
//! with both comments and literals out of the way.
//!
//! The scanner knows each language's literal syntax: Rust's `"…"`, `b"…"`,
//! `c"…"`, raw `r#"…"#` (with any number of `#`, and `br`/`cr` prefixes),
//! `'c'` and `b'c'` (told apart from lifetimes and labels such as `'a`), and
//! nested block comments; Go's `"…"`, raw `` `…` ``, runes `'c'`, and block
//! comments that do not nest. Unterminated literals and comments run to the
//! end of the file. It does not validate anything: malformed code is the
//! compiler's to report.
use std::sync::LazyLock;

use ascend_builder::Language;
use regex::Regex;

/// At most this many tests per exercise: each runs in its own instance.
pub const MAX_TESTS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Code,
    Comment,
    Literal,
}

/// The source as consecutive (kind, byte range) pieces covering all of it.
fn segments(src: &str, lang: Language) -> Vec<(Kind, usize, usize)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut code_start) = (0, 0);
    while i < b.len() {
        let found = if b[i..].starts_with(b"//") {
            Some((Kind::Comment, b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |n| i + n)))
        } else if b[i..].starts_with(b"/*") {
            Some((Kind::Comment, block_comment_end(b, i, lang == Language::Rust)))
        } else {
            match lang {
                Language::Rust => rust_literal(b, i),
                Language::Go => go_literal(b, i),
            }
            .map(|end| (Kind::Literal, end))
        };
        match found {
            Some((kind, end)) => {
                if code_start < i {
                    out.push((Kind::Code, code_start, i));
                }
                out.push((kind, i, end));
                i = end;
                code_start = end;
            }
            // Every delimiter is ASCII, and a UTF-8 continuation byte never
            // equals an ASCII one, so stepping by bytes is safe.
            None => i += 1,
        }
    }
    if code_start < b.len() {
        out.push((Kind::Code, code_start, b.len()));
    }
    out
}

fn block_comment_end(b: &[u8], start: usize, nested: bool) -> usize {
    let (mut depth, mut i) = (0usize, start);
    while i < b.len() {
        if b[i..].starts_with(b"/*") && (nested || depth == 0) {
            depth += 1;
            i += 2;
        } else if b[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    b.len()
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

/// `"…"` from the opening quote at `i`, honouring backslash escapes. Stops
/// at a newline too when `single_line` (Go's interpreted strings).
fn quoted_end(b: &[u8], i: usize, single_line: bool) -> usize {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => return j + 1,
            b'\n' if single_line => return j,
            _ => j += 1,
        }
    }
    b.len()
}

/// A character literal at `i` (the opening `'`), or `None` when the quote
/// starts something else (a Rust lifetime or label).
fn char_end(b: &[u8], i: usize) -> Option<usize> {
    match b.get(i + 1)? {
        // An escape: `'\n'`, `'\''`, `'\u{1F600}'`. The closing quote is
        // after the escaped character.
        b'\\' => b.get(i + 3..(i + 14).min(b.len()))?.iter().position(|&c| c == b'\'').map(|n| i + 3 + n + 1),
        b'\'' | b'\n' => None,
        &lead => {
            // The character's UTF-8 width, from its leading byte.
            let width = match lead {
                0..0x80 => 1,
                0xC0..0xE0 => 2,
                0xE0..0xF0 => 3,
                _ => 4,
            };
            (b.get(i + 1 + width) == Some(&b'\'')).then_some(i + 2 + width)
        }
    }
}

fn rust_literal(b: &[u8], i: usize) -> Option<usize> {
    if i > 0 && is_ident(b[i - 1]) {
        return None;
    }
    // An optional prefix: b, c, r, br, cr.
    let mut j = i;
    if matches!(b[j], b'b' | b'c') {
        j += 1;
    }
    let raw = b.get(j) == Some(&b'r');
    if raw {
        j += 1;
    }
    if raw {
        let hashes = b[j..].iter().take_while(|&&c| c == b'#').count();
        if b.get(j + hashes) != Some(&b'"') {
            return None; // `r#ident`, or just an identifier
        }
        let mut close = vec![b'"'];
        close.extend(std::iter::repeat_n(b'#', hashes));
        let body = j + hashes + 1;
        return Some(
            b[body..]
                .windows(close.len())
                .position(|w| w == close.as_slice())
                .map_or(b.len(), |n| body + n + close.len()),
        );
    }
    match b.get(j)? {
        b'"' if j == i || b[i] == b'b' || b[i] == b'c' => Some(quoted_end(b, j, false)),
        b'\'' if j == i || (j == i + 1 && b[i] == b'b') => char_end(b, j),
        _ => None,
    }
}

fn go_literal(b: &[u8], i: usize) -> Option<usize> {
    match b[i] {
        b'"' => Some(quoted_end(b, i, true)),
        b'`' => Some(b[i + 1..].iter().position(|&c| c == b'`').map_or(b.len(), |n| i + 1 + n + 1)),
        b'\'' => char_end(b, i),
        _ => None,
    }
}

/// The source with comments removed: a line comment up to (not including)
/// its newline, a block comment replaced by one space plus the newlines it
/// held, so tokens either side stay apart and lines keep their numbers.
/// Literals are kept verbatim.
pub fn strip_comments(src: &str, lang: Language) -> String {
    let mut out = String::with_capacity(src.len());
    for (kind, from, to) in segments(src, lang) {
        let text = &src[from..to];
        match kind {
            Kind::Comment if text.starts_with("/*") => {
                out.push(' ');
                out.extend(text.chars().filter(|&c| c == '\n'));
            }
            Kind::Comment => {}
            _ => out.push_str(text),
        }
    }
    out
}

/// Code alone: comments as in [`strip_comments`], and every literal's
/// characters (delimiters included) turned into spaces, newlines kept.
fn code_only(src: &str, lang: Language) -> String {
    let mut out = String::with_capacity(src.len());
    for (kind, from, to) in segments(src, lang) {
        let text = &src[from..to];
        match kind {
            Kind::Code => out.push_str(text),
            Kind::Comment if text.starts_with("//") => {}
            Kind::Comment | Kind::Literal => {
                out.push(' ');
                out.extend(text.chars().map(|c| if c == '\n' { '\n' } else { ' ' }));
            }
        }
    }
    out
}

/// The tests in an exercise's test file, in file order, as the test
/// framework names them: what the grader runs one at a time.
///
/// Rust: each top-level function under an attribute whose path ends in
/// `test` (`#[test]`, `#[tokio::test]`, `#[tokio::test(start_paused =
/// true)]`). Go: each top-level `func TestXxx(t *testing.T)`, as `go test`
/// finds them (not methods, not `TestMain`, not `Testxxx`).
pub fn test_names(src: &str, lang: Language) -> Result<Vec<String>, String> {
    let code = code_only(src, lang);
    let names = match lang {
        Language::Rust => rust_tests(&code)?,
        Language::Go => go_tests(&code),
    };
    if names.is_empty() {
        return Err(match lang {
            Language::Rust => "the test file has no tests (a top-level `#[test] fn`)".into(),
            Language::Go => "the test file has no tests (a top-level `func TestXxx(t *testing.T)`)".into(),
        });
    }
    if names.len() > MAX_TESTS {
        return Err(format!("the test file has {} tests; the limit is {MAX_TESTS}", names.len()));
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(dup) = names.iter().find(|n| !seen.insert(n.as_str())) {
        return Err(format!("the test `{dup}` is defined twice"));
    }
    Ok(names)
}

fn line_of(code: &str, at: usize) -> usize {
    code[..at].bytes().filter(|&c| c == b'\n').count() + 1
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

/// One attribute starting at `#`: its path (`tokio::test`), whether it is
/// an inner one (`#![…]`), and where it ends. `None` if this `#` does not
/// start an attribute.
fn attribute(b: &[u8], i: usize) -> Option<(String, bool, usize)> {
    let mut j = i + 1;
    let inner = b.get(j) == Some(&b'!');
    if inner {
        j += 1;
    }
    j = skip_ws(b, j);
    if b.get(j) != Some(&b'[') {
        return None;
    }
    let start = skip_ws(b, j + 1);
    let mut end = start;
    while b.get(end).is_some_and(|&c| is_ident(c) || c == b':') {
        end += 1;
    }
    let path = String::from_utf8_lossy(&b[start..end]).into_owned();
    // The matching `]`; literals are already blanked, so brackets in
    // strings cannot confuse it.
    let mut depth = 0usize;
    let mut k = j;
    while k < b.len() {
        match b[k] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some((path, inner, k + 1));
                }
            }
            _ => {}
        }
        k += 1;
    }
    Some((path, inner, b.len()))
}

fn last_segment(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

fn ident_at(b: &[u8], i: usize) -> (&str, usize) {
    let mut end = i;
    while b.get(end).is_some_and(|&c| is_ident(c)) {
        end += 1;
    }
    (std::str::from_utf8(&b[i..end]).unwrap_or(""), end)
}

fn rust_tests(code: &str) -> Result<Vec<String>, String> {
    let b = code.as_bytes();
    let mut names = Vec::new();
    let (mut depth, mut i) = (0usize, 0usize);
    while i < b.len() {
        match b[i] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'#' => {
                let Some((path, inner, end)) = attribute(b, i) else {
                    i += 1;
                    continue;
                };
                if inner || last_segment(&path) != "test" {
                    i = end;
                    continue;
                }
                let line = line_of(code, i);
                if depth > 0 {
                    return Err(format!(
                        "the test at line {line} is inside a module or block; put tests at the top level of the test file"
                    ));
                }
                // Further attributes, then the function's header.
                let mut j = skip_ws(b, end);
                while b.get(j) == Some(&b'#') {
                    let Some((other, _, after)) = attribute(b, j) else { break };
                    match last_segment(&other) {
                        "should_panic" => {
                            return Err(format!(
                                "the test at line {line} uses #[should_panic], which cannot pass: wasm32-wasip1 aborts on a panic"
                            ));
                        }
                        "ignore" => {
                            return Err(format!("the test at line {line} is #[ignore]d, so it would never pass"));
                        }
                        _ => {}
                    }
                    j = skip_ws(b, after);
                }
                let name = loop {
                    let (word, after) = ident_at(b, j);
                    match word {
                        "pub" => {
                            j = skip_ws(b, after);
                            if b.get(j) == Some(&b'(') {
                                j = b[j..].iter().position(|&c| c == b')').map_or(b.len(), |n| j + n + 1);
                            }
                        }
                        // `extern "C"`: the ABI string is blanked already.
                        "async" | "unsafe" | "const" | "extern" => j = after,
                        "fn" => {
                            let (name, _) = ident_at(b, skip_ws(b, after));
                            break Some(name);
                        }
                        _ => break None,
                    }
                    j = skip_ws(b, j);
                };
                match name {
                    Some(name) if !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) => {
                        names.push(name.to_string());
                    }
                    _ => return Err(format!("the #[{path}] attribute at line {line} is not on a function")),
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Ok(names)
}

static GO_TEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^func[ \t]+(Test\w*)[ \t]*\(([^)]*)\)").expect("static regex"));

fn go_tests(code: &str) -> Vec<String> {
    GO_TEST
        .captures_iter(code)
        .filter(|c| {
            let name = &c[1];
            // `go test`'s rule: `Test`, or `Test` and then not a lower-case letter.
            let after = name["Test".len()..].chars().next();
            after.is_none_or(|ch| !ch.is_lowercase()) && c[2].contains("*testing.T")
        })
        .map(|c| c[1].to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: Language = Language::Rust;
    const GO: Language = Language::Go;

    #[test]
    fn comments_go_and_literals_stay_in_rust() {
        let src = "let a = x.clone(); // x.clone()\nlet s = \"// not a comment\"; /* a\n /* nested */ x.clone() */ y";
        assert_eq!(strip_comments(src, RUST), "let a = x.clone(); \nlet s = \"// not a comment\";  \n y");
        // Raw strings, with and without hashes, keep comment-like text.
        let raw = r####"r##"/* "# still */"##; r"//"; br##"x"#y"##; cr"/*"; //gone"####;
        assert_eq!(strip_comments(raw, RUST), r####"r##"/* "# still */"##; r"//"; br##"x"#y"##; cr"/*"; "####);
        // Escaped quotes do not end a string; byte and C strings are strings.
        assert_eq!(strip_comments(r#""a\"//b" b"//" c"/*" // c"#, RUST), r#""a\"//b" b"//" c"/*" "#);
    }

    #[test]
    fn rust_characters_and_lifetimes_are_told_apart() {
        // `'"'` is a character, so the `"` does not open a string that would
        // swallow the comment.
        assert_eq!(strip_comments("let q = '\"'; // c", RUST), "let q = '\"'; ");
        assert_eq!(strip_comments(r"let q = '\''; // c", RUST), r"let q = '\''; ");
        assert_eq!(strip_comments(r"let q = b'\\'; // c", RUST), r"let q = b'\\'; ");
        assert_eq!(strip_comments("let e = 'é'; // c", RUST), "let e = 'é'; ");
        assert_eq!(strip_comments(r"let u = '\u{1F600}'; // c", RUST), r"let u = '\u{1F600}'; ");
        // A lifetime and a label are not characters.
        let src = "fn f<'a>(x: &'a str) -> &'a str { 'outer: loop { break 'outer; } x } // c";
        assert_eq!(strip_comments(src, RUST), &src[..src.len() - 4]);
        // `r#type` is a raw identifier, not a raw string.
        assert_eq!(strip_comments("let r#type = 1; // c", RUST), "let r#type = 1; ");
    }

    #[test]
    fn go_comments_do_not_nest_and_raw_strings_have_no_escapes() {
        assert_eq!(strip_comments("a /* /* */ b */", GO), "a   b */");
        assert_eq!(strip_comments("s := `C:\\` // c\nt := \"//\"", GO), "s := `C:\\` \nt := \"//\"");
        assert_eq!(strip_comments("r := '\"' // c", GO), "r := '\"' ");
        assert_eq!(strip_comments("r := '\\'' // c", GO), "r := '\\'' ");
        // An unterminated interpreted string ends at its line.
        assert_eq!(strip_comments("s := \"open\n// c\nx", GO), "s := \"open\n\nx");
    }

    #[test]
    fn line_numbers_survive_block_comments() {
        let src = "a\n/* one\ntwo */\nb";
        assert_eq!(strip_comments(src, RUST).lines().count(), src.lines().count());
    }

    #[test]
    fn rust_test_names_from_attributes() {
        let src = r##"use exercise::*;

#[test]
fn plain() {}

#[tokio::test]
async fn with_tokio() {}

#[tokio::test(start_paused = true, flavor = "current_thread")]
async fn with_arguments() {}

#[::core::prelude::v1::test]
#[allow(clippy::unwrap_used)]
pub fn full_path() {}

// #[test]
// fn commented_out() {}

/* #[test] fn in_block() {} */

#[cfg(test)]
fn helper() -> &'static str { "#[test] fn in_a_string() {}" }

#[test_case(1)]
fn not_a_test(_: i32) {}
"##;
        assert_eq!(test_names(src, RUST).unwrap(), ["plain", "with_tokio", "with_arguments", "full_path"]);
    }

    #[test]
    fn rust_test_files_that_cannot_work_are_refused() {
        let err = |src: &str| test_names(src, RUST).unwrap_err();
        assert!(err("fn helper() {}").contains("no tests"));
        assert!(err("mod tests {\n    #[test]\n    fn inner() {}\n}").contains("line 2 is inside a module"));
        assert!(err("#[test]\n#[should_panic]\nfn p() {}").contains("should_panic"));
        assert!(err("#[test]\n#[ignore]\nfn p() {}").contains("ignore"));
        assert!(err("#[test]\nstruct S;").contains("not on a function"));
        assert!(err("#[test]\nfn a() {}\n#[test]\nfn a() {}").contains("defined twice"));
        let many: String = (0..21).map(|i| format!("#[test]\nfn t{i}() {{}}\n")).collect();
        assert!(err(&many).contains("limit is 20"));
    }

    #[test]
    fn go_test_names_follow_go_test() {
        let src = "package exercise

import \"testing\"

func TestMain(m *testing.M) { m.Run() }

func TestAdds(t *testing.T) {}

func Testlower(t *testing.T) {}

func (s *suite) TestMethod(t *testing.T) {}

// func TestCommented(t *testing.T) {}

/*
func TestInBlock(t *testing.T) {}
*/

var s = `
func TestInRawString(t *testing.T) {}
`

func Test_underscore(t *testing.T) {}

func TestHelper(x int) {}

func BenchmarkAdds(b *testing.B) {}

func Test(t *testing.T) {}
";
        assert_eq!(test_names(src, GO).unwrap(), ["TestAdds", "Test_underscore", "Test"]);
        assert!(test_names("package exercise\n", GO).unwrap_err().contains("no tests"));
    }
}
