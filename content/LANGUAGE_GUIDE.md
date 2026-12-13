# Language track guide

The language tracks (`rust`, `go`; elective, see `OUTLINE.md`) teach an engineer who is already fluent in
one language to write another the way its community does. This guide is for whoever writes those lessons,
person or model. `CONTENT_GUIDE.md` still applies in full (front matter, voice, quiz and YAML rules, the
depth bar); this file says what is different and adds the exercise form these tracks use.

## Who the lessons are for

Someone who ships Python (or TypeScript, or Java) every day and has read the track's entry lesson
([Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials),
[Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials)). They know what a hash
map, a closure, a thread and an HTTP handler are. They do not need syntax taught; a construct is
introduced by using it in real code with one sentence on what is new. What they lack is judgement: which of
five ways that compile is the one a maintainer of a well-known crate or a Go team at a large company would
write, and why.

Never explain what programming is. Never write a lesson that is a tour of syntax.

## The spine of a lesson

Every lesson follows the same arc. The section titles are yours; the order is not.

1. **The habit.** Open with a short, realistic piece of code written the way a fluent Python engineer
   writes their first month of Rust or Go: it compiles, it works, and it is the wrong shape. Show the
   Python it came from when that makes the transliteration obvious. Say what goes wrong with it: the
   review comment it draws, the bug it hides, or the cost it pays.
2. **The idiom, and the mechanism behind it.** The same code as an experienced engineer writes it, then
   why that shape is the natural one: what the compiler checks, what the runtime does, what the type now
   promises its caller. An idiom without its mechanism is folklore; the reader should be able to derive
   the rule next time, not recall it.
3. **What the community settled on.** Name the source: the document and its section, the lint, the
   standard-library precedent (see "Citing the canon"). Where the community is split, say so, give the
   majority position and the serious dissent, and then say what this course recommends and why. Do not
   present one company's style guide as the language's.
4. **When to break the rule.** Every idiom has a boundary: the hot loop, the FFI edge, the prototype, the
   public API that cannot change. Give the concrete condition, not "use judgement".
5. **How it fails in production.** At least two failure modes with the symptom, the diagnosis and the
   fix (the depth bar asks for three; two is the floor when the topic is API shape rather than runtime
   behaviour).
6. **What a reviewer flags.** A short list of the specific things a senior reviewer comments on in this
   area, each with the fix. This replaces "What mid-level engineers get wrong" in these tracks.
7. **Exercises**, **Senior signals**, **Check yourself**, as below.

The general depth bar's "Interviewer follow-ups" and "What mid-level engineers get wrong" sections are
not used in these tracks: "What a reviewer flags" and "Senior signals" carry that weight.

Length is 2,500 to 4,500 words of prose, counted the way `make minutes` counts (code, tables and the
exercise and quiz blocks are left out), and never above 5,000. If a lesson's outline line cannot be
covered in that without squeezing a mechanism into a sentence, cover fewer subtopics properly and say
which one you left for a neighbour.

### What changes in the depth bar

- **Complete code** means the code compiles on the pinned toolchain (edition 2024 for Rust), or fails
  exactly as shown. The versions are in `crates/builder/toolchain/rust-version` and `go-version`, the one
  source of truth: learners' code is compiled with exactly those, and so is every lesson block in CI. Write
  against them, not your local `stable` (`scripts/check_code_blocks.py` says when yours differs). Compile every block you write (see "Code blocks" below for how a block is
  compiled and marked). Paste real compiler output for any error or warning you show; never write one
  from memory. Trim long output with a line saying what was cut.
- **Quantified** applies where the lesson makes a claim about cost (a clone, an allocation, dynamic
  dispatch, a goroutine, a lock). Measure it on this machine and state the versions and the hardware, as
  the essentials lessons do. A lesson about API shape may have fewer than three numbers; it must not
  invent any.
- **Version-honest.** Say which release an API or behaviour arrived in when a reader on an older
  toolchain would be surprised (`errors.Join` in Go 1.20, `async fn` in traits in Rust 1.75). If you are
  not certain, test it or leave the version out.
- **Visualisations** are optional. Use one when the catalogue already covers the mechanism
  (`memory`/`ownership-borrowing`, `memory`/`reference-counting`, `concurrency`/`channels`, `mutex`,
  `deadlock`, `race-condition`, `producer-consumer`, `semaphore`, `system`/`backpressure`).
- **Connections.** Link the essentials lesson and the lesson in the *other* language track that covers
  the same ground, when it exists (errors in Rust and errors in Go teach each other).

## Citing the canon

Cite by document and section name in the prose ("Go Code Review Comments, 'Receiver Type'", "Rust API
Guidelines, C-CONV", "clippy's `needless_range_loop`"). Link only to the pages below, exactly as written,
and name the section in words instead of guessing an anchor. Never invent a quotation; paraphrase unless
you have the text in front of you.

Rust

- The Rust Programming Language: `https://doc.rust-lang.org/book/`
- The standard library: `https://doc.rust-lang.org/std/`
- The Rust Reference: `https://doc.rust-lang.org/reference/`
- Rust API Guidelines: `https://rust-lang.github.io/api-guidelines/` (checklist:
  `https://rust-lang.github.io/api-guidelines/checklist.html`)
- Clippy's lint list: `https://rust-lang.github.io/rust-clippy/master/index.html`
- The Cargo Book: `https://doc.rust-lang.org/cargo/`
- The Rustonomicon: `https://doc.rust-lang.org/nomicon/`
- Asynchronous Programming in Rust: `https://rust-lang.github.io/async-book/`
- Release announcements: `https://blog.rust-lang.org/` (name the release; link the post once you have
  opened it)
- The Tokio tutorial: `https://tokio.rs/tokio/tutorial`
- The Rust Performance Book: `https://nnethercote.github.io/perf-book/`
- A crate's documentation: `https://docs.rs/<crate>`

Go

- Effective Go: `https://go.dev/doc/effective_go`
- Go Code Review Comments: `https://go.dev/wiki/CodeReviewComments`, and other pages of the Go wiki
  under `https://go.dev/wiki/` once you have opened them (for example `https://go.dev/wiki/MutexOrChannel`)
- Google's Go style guide: `https://google.github.io/styleguide/go/` (guide, decisions, best practices)
- The Go specification: `https://go.dev/ref/spec`, and the memory model: `https://go.dev/ref/mem`
- The Go FAQ: `https://go.dev/doc/faq`
- The Go modules reference: `https://go.dev/ref/mod`; "Organizing a Go module":
  `https://go.dev/doc/modules/layout`; Go doc comments: `https://go.dev/doc/comment`
- Release notes: `https://go.dev/doc/go1.<N>` (for example `https://go.dev/doc/go1.25`)
- The Go blog: `https://go.dev/blog/` (name the post; a post may be linked directly once you have
  opened it, for example `https://go.dev/blog/errors-are-values`, `https://go.dev/blog/go1.13-errors`,
  `https://go.dev/blog/pipelines`, `https://go.dev/blog/context`, `https://go.dev/blog/package-names`)
- Go Proverbs: `https://go-proverbs.github.io/`
- A package's documentation: `https://pkg.go.dev/<import path>`
- Staticcheck's checks: `https://staticcheck.dev/docs/checks`
- Uber's Go style guide: `https://github.com/uber-go/guide/blob/master/style.md` (one company's
  conventions; say so when you cite it)

Standards and platform documentation. An RFC may be cited by number and section and linked as
`https://www.rfc-editor.org/rfc/rfc<number>` (for example RFC 9457 for problem details). The official
documentation of a platform a lesson depends on (Kubernetes at `https://kubernetes.io/docs/`, PostgreSQL
at `https://www.postgresql.org/docs/`, OpenTelemetry at `https://opentelemetry.io/docs/`) may be linked
by page once you have opened it.

Essays and post-mortems. Some of the community's positions live in an essay by a maintainer or in an
organisation's own incident report, not in a manual. You may name one in the prose with its author, title
and year, and link it, when you have opened it and it is the primary source for the claim (the author
arguing the position, the organisation describing its own outage). At most three per lesson; never a
secondary summary, a forum thread or a video.

Books (name them, no link): *Programming Rust* (Blandy, Orendorff, Tindall), *Rust for Rustaceans*
(Gjengset), *The Go Programming Language* (Donovan, Kernighan), *100 Go Mistakes and How to Avoid Them*
(Harsanyi), *Concurrency in Go* (Cox-Buday).

## Code blocks

Every `rust` and `go` block in a lesson is checked in CI (`scripts/check_code_blocks.py`), so that
"compiles on the pinned toolchain" stays true after the lesson is written. That includes the code in
quiz questions and their explanations: a "what does this print?" question whose program does not do
what the answer says is the worst kind of error. (Exercise blocks are graded separately, by the real
grader.) Blocks are compiled natively against the lesson manifests in `solutions/examples/rust/` and
`solutions/examples/go/`, which are a superset of what exercises may use, so lesson code is written as
a reader would write it on their own machine (`#[tokio::main]` on the default multi-threaded runtime, a
real `TcpListener`). If a lesson needs a crate or module that is not in the manifest, add it there.
Test code in blocks and example files (`#[cfg(test)]` modules, `#[test]` and `#[tokio::test]`
functions, Go's `func TestX(t *testing.T)`) is compiled too, as the test build would compile it, and
never run.

A block passes in one of two ways:

- **It compiles on its own**, with the blessed dependencies available. A Rust block is then one crate
  (edition 2024): a library, or a program if it has `fn main`. A Go block is one file and starts with
  its `package` clause. Prefer this when the block is short enough to be a whole file: the reader can
  paste it and nothing is implied.
- **It is an excerpt of a complete example file.** Put the whole program in
  `solutions/examples/<lesson-slug>/<name>.rs` or `.go` (one file is one program: a Rust crate, or a
  single-file Go package), and show the part that matters in the lesson. The block must appear in one
  of that lesson's example files exactly, as consecutive lines (a common leading indent may be removed).
  The example files are compiled; the excerpt is checked against them. This is the normal form for Go,
  where the package clause, imports and supporting types would bury the three lines the paragraph is
  about, and for any Rust example too long to repeat.

An example file that no block quotes is an error (a leftover), with one exception: the program behind a
number or a transcript the lesson shows without its code. Keep it beside the lesson so the number can be
reproduced, and make its first line `// aux: <what it measures or produces>`. It is compiled like the
rest.

Words after the language in the fence's info string change the check:

- ```` ```rust repo:crates/api/src/error.rs ```` — the block quotes this repository's own code (the
  Rust track reads this app's backend as its worked example). It must appear in that file exactly, as
  consecutive lines, and is not compiled separately. When the file changes, the check fails and the
  lesson is updated: a lesson never quotes code that is no longer there. Works for any language
  (`ts repo:web/src/lib/api.ts`).

- ```` ```rust fails ```` and ```` ```go fails ```` — the block must *not* compile (on its own, or as
  an excerpt of an example file named `<name>.fails.rs` or `<name>.fails.go`, which must not compile).
  Follow it with the compiler's real output in a `text` block.
- ```` ```rust fragment ```` and ```` ```go fragment ```` — not checked. For a line or two quoted inside
  an argument (`defer t.Stop()`), never for code the reader is meant to learn from. Keep these rare.
  Code that uses compile-time-checked query macros (`sqlx::query!` and its family) is a fragment
  too: they need a database at build time, and the check never connects to one. Any output the
  lesson shows for such code comes from a real build you ran, against a real database.

Warnings do not fail a block (teaching code often has an unused variable), but do not show code a
linter would flag unless that is the point being made. Output goes in a `text` block directly after
the program that printed it, and is what the program really printed.

## Exercises: real compilers, real tests

Exercises in these tracks are **program exercises**. The learner edits one file; the server compiles it
together with the exercise's test file, runs every test, and checks the compiler's and the linter's
warnings. Nothing runs in the browser. An exercise passes when every test passes, the learner's file has
no warnings, and no `forbid` rule matches.

````markdown
```exercise
id: wrap-the-cause
title: "Fix it: keep the cause when you add context"
prompt: |
  `load` reports every failure as the same string, so a caller cannot tell a missing key from a
  malformed value. Give it an error type a caller can match on, and keep the underlying error as the
  `source`.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    pub fn load(raw: &str, key: &str) -> Result<u16, String> {
        todo!()
    }
test_file:
  rust: |
    use exercise::*;

    #[test]
    fn a_missing_key_is_its_own_variant() {
        assert!(matches!(load("a=1", "port"), Err(ConfigError::Missing(k)) if k == "port"));
    }
lints: [clippy::unwrap_used]
forbid:
  - pattern: '\bString\b\s*>\s*\{'
    message: "Return a typed error, not a String."
hints:
  - "What can a caller do differently for each failure? Those are your variants."
time_limit_ms: 3000
```
````

Fields that differ from the Python and JavaScript form:

- `languages` is `[rust]` or `[go]`: one language per exercise in these tracks.
- `starter.<lang>` is the learner's whole file. Rust: `src/lib.rs` of a crate named `exercise`, edition
  2024. Go: `exercise.go`, `package exercise`.
- `test_file.<lang>` is shown to the learner, read-only, beside their code. Rust: an integration test
  (`use exercise::*;`), so it sees only the public API. Go: `exercise_test.go` in `package exercise` (or
  `exercise_test` to test only the exported API). There is no `entry` and no `tests` list.
- `lints` (optional) adds lints to the defaults for the learner's file. The defaults are rustc's warnings
  and `clippy::all` for Rust, `go vet` and staticcheck's default checks for Go. Add a lint by name when
  it is the point of the exercise (`clippy::unwrap_used`, `clippy::clone_on_ref_ptr`). Any `allow` or
  `expect` attribute in the learner's Rust (`#![allow(clippy::all)]`, `#[expect(dead_code)]`, through
  `cfg_attr` or a macro), and any staticcheck `//lint:ignore` or `//lint:file-ignore` directive in their
  Go, is itself a warning that fails the lint check, so neither a starter nor a solution may contain one.
  Attributes inside a dependency's macros and derives (`tokio::select!`, `#[derive(Deserialize)]`) are
  theirs and are fine. The usual case that needs care is a public trait with an `async fn`, which warns
  (`async_fn_in_trait`): declare the method as `fn name(&self) -> impl Future<Output = T> + Send`, which
  is what the lint recommends, and keep `async fn` in the implementations.
- `forbid` (optional) is a list of `{pattern, message}`: a regular expression matched against the
  learner's file with comments removed (string literals are kept as written, so a rule can match an
  import path such as `"sync/atomic"`), and what to tell them when it matches. Patterns use the
  syntax of Rust's `regex` crate: no lookaround and no backreferences. Use it for a constraint no
  lint expresses ("without `.clone()`", "without `panic`"). Keep patterns narrow; a learner should never
  trip one by accident.
- `time_limit_ms` is per test (default 3000).

### Two kinds of exercise

- **Fix it.** The starter does not compile, or compiles and fails tests: a borrow error to resolve, a
  goroutine that leaks, an error that loses its cause. Title it `"Fix it: …"`.
- **Make it idiomatic.** The starter compiles and passes every test, written the way the lesson's opening
  habit would write it. The tests stay green; the lint gate or a `forbid` rule is what fails until the
  code has the right shape. Title it `"Make it idiomatic: …"`. Say in the prompt which shape you are
  asking for, in words a reviewer would use, without giving the code.

Two exercises per lesson, one of each kind where the topic allows; one to three is acceptable. A
lesson whose subject cannot be exercised inside the sandbox at all (build tooling, profiling, shipping
binaries) may have none: give it a `## Try it locally` section instead, with the exact commands and what
the reader should see.

Designing the gate for "Make it idiomatic":

- The default lints rarely encode an idiom on their own. Add the lints that do, by name, in `lints`.
  For Rust these are usually in clippy's `pedantic` or `restriction` groups (`unwrap_used`,
  `manual_let_else`, `needless_pass_by_value`, `redundant_clone`, `map_err_ignore`,
  `clone_on_ref_ptr`); for Go, staticcheck checks that are off by default (the `ST1xxx` style checks).
  Confirm each lint fires on the starter and is quiet on the solution.
- Where no lint describes the idiom (most of Go's concurrency conventions), the judge is a `forbid`
  rule plus a behavioural test that closes the obvious workaround: forbid `time.Sleep` polling, and
  also test that `Close` returns promptly, so a ticker polling a flag fails too.
- Then try to beat your own gate with the laziest edit that would satisfy it (replace every `unwrap`
  with `expect("checked above")`, wrap the loop in a helper). If that passes, the gate is not the
  idiom: add a `forbid` rule for the shape that must go, or a test that the lazy edit fails. Such a
  test must still pass on the starter (in this kind of exercise the starter passes every test); if the
  only way to tell the idiom from the habit is a test the starter fails, the exercise is a "Fix it".
- Everything the gate checks is stated in the prompt, in a reviewer's words ("no `contains_key` check
  followed by a lookup"). A learner must never fail a rule they could not have known about.

### Rules

- **The starter must not pass, and the reference solution must.** Solutions live at
  `solutions/exercises/<lesson-slug>/<id>.rs` or `.go`. `cargo run -q -p ascend-api --
  --grade-solutions <lesson-slug>` grades them with the real compile service and sandbox, and also checks
  that the starter fails. CI runs it.
- **Test names are documentation.** The learner sees each test's name with its result, so name tests for
  the behaviour (`a_missing_key_is_its_own_variant`, `TestStopsWhenContextIsCancelled`). Three to eight
  tests. A failing test should say what was expected: `assert_eq!` with both values, `t.Errorf("Load(%q)
  = %v, want %v", …)` in the Go convention (got before want).
- **The verdict is deterministic.** The same code must get the same result every time. A test whose
  outcome depends on which ready branch `select!` or `select` happens to pick, on map iteration order,
  or on real time will record a learner's attempt as solved once and failed the next. Where a mistake
  shows only some of the time, repeat the scenario inside the test until it shows every time (fifty
  rounds under simulated time cost nothing), and confirm it: the reference solution passes 200 runs out
  of 200 and the mistake fails 200 out of 200.
- **A fixed solution must be warning-free.** Check the reference solution under the default lints plus
  the exercise's `lints`. Do not leave unrelated warnings in a starter (an unused import, a dead
  parameter) unless removing them is part of the task.
- **Formatted.** Starters, test files and solutions are `rustfmt` and `gofmt` clean
  (`scripts/check_program_exercises.py` checks it). Go is indented with tabs: inside a YAML block scalar
  that is the block's spaces followed by real tab characters. Make sure your editor does not turn them
  into spaces. A starter that is deliberately not valid syntax cannot be formatted: opt it out with a
  top-level YAML comment in the exercise block, `# starter-unformatted: <reason>`.
- **Only the blessed dependencies.** Rust: `tokio` (features `rt`, `macros`, `sync`, `time`,
  `test-util`, `io-util`), `axum` (`json`, `query`; no server), `tower` (`util`), `http-body-util`,
  `serde` (`derive`), `serde_json`, `thiserror`, `anyhow`, `futures`, `bytes`, `itertools`. Go: the
  standard library, `golang.org/x/sync`, `github.com/google/go-cmp`. Anything else is a compile error
  for the learner.
- **What the sandbox cannot do.** Tests run as WebAssembly (WASI) with no operating-system threads, no
  real sockets (nothing outside the test's own process can be reached), no files, no environment and no
  subprocesses. So:
  - Rust: no `std::thread::spawn`, no rayon, no multi-threaded Tokio runtime. `#[tokio::test]` (current
    thread) works, as do `tokio::spawn`, channels, `select!`, timeouts and `#[tokio::test(start_paused =
    true)]` for time. Test axum handlers with `tower::ServiceExt::oneshot`, not a listening server:
    `std::net` fails with "operation not supported on this platform", and the blessed crates have no
    `tokio::net` and no `axum::serve`.
  - Go: goroutines, channels, `select`, `context`, `sync` and timers all work, on one processor. There
    is no race detector. No `t.TempDir`, no `os.Getenv`.
  - Go's `net` package is an in-process network here (`net/net_fake.go` in the Go source): between the
    goroutines of one test, `httptest.NewServer` (and Go 1.27's `httptest.NewTestServer`), `net.Listen`
    with `net.Dial`, and `net.Pipe` all work, with a real `http.Client`, read deadlines and client
    timeouts (simulated inside a `synctest` bubble). Anything else fails at once: a host name fails its
    DNS lookup, and an address nothing in the test listens on is refused. Test a handler on its own with
    `httptest.NewRecorder`, which is shorter; when the exercise is about the client side (timeouts,
    retries, closing the body), start an `httptest.NewServer` and call it with a real client. Never
    depend on the outside world.
  - Each test runs in a fresh process, so tests cannot share state, and a test that deadlocks or loops
    only fails itself. The learner sees everything a failing test printed.
  - There is one processor. A data race that is flaky on a laptop is deterministic here: it either
    always shows or never does. That makes ordering bugs good "Fix it" material, and it means a test
    cannot rely on true parallelism to expose anything.
  - Time: do not sleep for real. Go tests that involve time or leaked goroutines run inside a
    `testing/synctest` bubble (stable since Go 1.25, works here): time is simulated, `synctest.Wait`
    settles every goroutine, and a goroutine still blocked when the bubble ends fails the test with a
    dump of where it is parked. Two things to design around: simulated time stops advancing once the
    test function returns, so a test must wait for the goroutines it started; and a goroutine waiting
    on a mutex is not "durably blocked", so time does not advance past it. Rust tests use
    `#[tokio::test(start_paused = true)]`.
  Teach threads, the race detector, sockets and databases in prose with measured output, and leave
  hands-on practice with them to the track's capstone, which runs on the learner's machine.

## Quizzes: predict and review

Four to six questions as usual, with at least two of these kinds:

- **Predict.** Show a short program and ask what it does: whether it compiles, which error it gives,
  what it prints. The wrong options are the answers a Python engineer's intuition gives.
- **Review.** Show a short diff or function and ask which change a senior reviewer would ask for, or
  which line carries the bug.

A question may contain a fenced code block. Write `q` as a literal block scalar and keep the fence inside
it (so it is indented with the text):

````markdown
```quiz
- q: |-
    What does this print?

    ```go
    var p *MyErr
    var err error = p
    fmt.Println(err == nil)
    ```
  options: ["`true`", "`false`", "It does not compile", "It panics at run time"]
  answer: 1
  explanation: >-
    …
```
````

Options are one line each and may use `` `code` `` spans, but not blocks. Keep code in a question under
about fifteen lines. `make quizzes` still applies.

## Before you finish a lesson

1. Every code block compiled (or failed as shown) on the pinned toolchain.
2. Each exercise: the starter fails, the solution passes, the solution is warning-free and formatted.
3. Each citation names a real document and section from the list above.
4. `make quizzes`, `make minutes`, and the content validator pass.
5. Read the lesson once from the top as the reader: is there any paragraph that teaches syntax instead
   of judgement? Cut it.
