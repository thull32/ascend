//! Compiled test binaries (Rust, Go): validated, compiled, and run with one
//! fresh instance per test.
//!
//! The module comes from the builder, which runs compilers on learner source
//! and is trusted less than this service, so it is handled as hostile: size
//! capped, compiled here from wasm bytes (never loaded as precompiled
//! machine code), and refused unless everything it imports is WASI preview 1.
//!
//! Each test gets its own [`Store`] and instance of the one compiled
//! [`Module`]. `wasm32-wasip1` aborts on panic, so libtest cannot survive a
//! failing test; a fresh instance per test also means a global one test
//! mutates is pristine in the next, and a test that wrecks the process takes
//! only itself down.
use std::time::{Duration, Instant};

use wasmtime::{Config, Engine, ExternType, InstancePre, Linker, Module, Store, StoreLimitsBuilder, Strategy, Trap};
use wasmtime_wasi::p1;
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{I32Exit, WasiCtxBuilder};

use crate::sandbox::{Host, Inner, TICK, current_thread, internal, on_own_thread, tail, ticks};
use crate::{GradeError, Grader, ProgramJob, ProgramOutcome, Stop, TestHarness, TestRun};

/// The largest test binary accepted. A Go test binary that imports
/// `net/http` is about 9 MiB; Rust ones with tokio and axum a few MiB.
pub const MAX_PROGRAM_BYTES: usize = 32 << 20;
/// Language runtime start-up on top of each test's own limit. Measured per
/// test (instantiate, runtime and package initialisers, a trivial test):
/// about 1.5 ms for the Go binary above (`net/http` included) and 0.1 to
/// 0.3 ms for Rust. The rest is headroom for a loaded machine.
pub(crate) const STARTUP_ALLOWANCE: Duration = Duration::from_millis(250);
/// Everything a test prints. A write past this traps, which ends the test.
const OUTPUT_CAP: usize = 1 << 20;
/// What a [`TestRun`] keeps of the output (see [`excerpt`]).
const OUTPUT_TAIL: usize = 8 << 10;
/// The only import module a test binary may use.
const WASI_P1: &str = "wasi_snapshot_preview1";
/// Table slots per instance. Go's function table has one per function (tens
/// of thousands); this stops a module from declaring a huge one.
const TABLE_ELEMENTS: usize = 1 << 20;

/// The engine and linker for test binaries.
///
/// Separate from the interpreters' engine for two reasons. Compile cost: the
/// interpreters are compiled once at boot, but a test binary is compiled on
/// every submission, and a Go one is megabytes of code (the measurements are
/// in [`engine`]). And sleeping: the WASI calls here are the async variants,
/// so a test blocked in `poll_oneoff` (`time.Sleep`, a timer that never
/// fires) can be abandoned at its deadline. Epoch interruption only stops
/// code that is running, and a sleeping guest is in host code.
pub(crate) struct Programs {
    pub(crate) engine: Engine,
    linker: Linker<Host>,
}

impl Programs {
    pub(crate) fn new() -> Result<Self, GradeError> {
        let engine = engine()?;
        let mut linker: Linker<Host> = Linker::new(&engine);
        p1::add_to_linker_async(&mut linker, |h: &mut Host| &mut h.wasi).map_err(internal)?;
        Ok(Self { engine, linker })
    }
}

/// Winch, Wasmtime's baseline compiler, on one thread.
///
/// A test binary is compiled on every submission, so compile time is most
/// of a job. Measured with a 9.1 MB Go test binary that imports `net/http`
/// and a 4.3 MB Rust one, on two cores (RAYON_NUM_THREADS=2):
///
/// | setting                             | Go     | Rust   |
/// |-------------------------------------|--------|--------|
/// | Cranelift `speed` (the interpreters) | 2.1 s  | 0.15 s |
/// | Cranelift `none`                    | 1.6 s  | 0.11 s |
/// | Cranelift `none`, single-pass regalloc | 1.0 s | 0.07 s |
/// | Winch                               | 0.37 s | 0.03 s |
/// | Winch, one thread                   | 0.50 s | 0.04 s |
///
/// Winch's code is slower, but learner tests run for milliseconds. It is
/// Tier 1 on x86_64 like Cranelift (its bugs are security bugs upstream),
/// supports epoch interruption, and compiles in linear time, so a hostile
/// module cannot make compiling superlinear. One thread keeps a job to the
/// one core its slot stands for; the interpreters' engine is only compiled
/// at boot, so parallel compilation stays on there.
fn engine() -> Result<Engine, GradeError> {
    let mut config = Config::new();
    config.epoch_interruption(true);
    config.strategy(Strategy::Winch);
    config.parallel_compilation(false);
    // As for the interpreters: room for deep recursion in the learner's
    // code. Async calls run the guest on a fiber stack of this size.
    config.max_wasm_stack(8 << 20);
    config.async_stack_size(9 << 20);
    Engine::new(&config).map_err(internal)
}

impl Grader {
    /// Runs every test of a compiled test binary, each in a fresh instance,
    /// once a slot is free. One slot covers the whole job, compile included.
    /// Refuses with [`GradeError::Busy`] if none frees up within the queue
    /// timeout. A module that is not acceptable is an `Ok` outcome with
    /// [`ProgramOutcome::load_error`] set, not an error.
    pub async fn run_program(&self, job: ProgramJob) -> Result<ProgramOutcome, GradeError> {
        let permit = tokio::time::timeout(self.inner.options.queue_timeout, self.inner.slots.acquire())
            .await
            .map_err(|_| GradeError::Busy)?
            .map_err(internal)?;
        let inner = self.inner.clone();
        let outcome = on_own_thread(move || run_program_blocking(&inner, job)).await;
        drop(permit);
        outcome
    }
}

fn run_program_blocking(inner: &Inner, job: ProgramJob) -> Result<ProgramOutcome, GradeError> {
    let started = Instant::now();
    let per_test = job.time_limit + STARTUP_ALLOWANCE;
    let budget = job.budget();
    let pre = match load(&inner.programs, &job.wasm) {
        Ok(pre) => pre,
        Err(reason) => {
            return Ok(ProgramOutcome { load_error: Some(reason), tests: vec![], budget, elapsed: started.elapsed() });
        }
    };
    drop(job.wasm);
    let runtime = current_thread()?;
    let tests =
        job.tests.iter().map(|name| runtime.block_on(run_test(inner, &pre, job.harness, name, per_test))).collect();
    Ok(ProgramOutcome { load_error: None, tests, budget, elapsed: started.elapsed() })
}

/// Validates and compiles an untrusted module. The error is for the learner
/// (and whoever reads the logs): no test ran.
fn load(programs: &Programs, wasm: &[u8]) -> Result<InstancePre<Host>, String> {
    if wasm.len() > MAX_PROGRAM_BYTES {
        return Err(format!(
            "The test binary is {:.1} MiB; the limit is {} MiB.",
            wasm.len() as f64 / f64::from(1 << 20),
            MAX_PROGRAM_BYTES >> 20
        ));
    }
    // A core module, version 1: not a component, not text, and not anything
    // Wasmtime would treat as its own precompiled output. (`Module::new`
    // never deserialises, and the `wat` feature is off; this says why the
    // bytes were refused in plain words.)
    if !wasm.starts_with(b"\0asm\x01\0\0\0") {
        return Err("The test binary is not a WebAssembly module.".into());
    }
    let module = Module::new(&programs.engine, wasm)
        .map_err(|e| clip(&format!("The test binary is not a valid WebAssembly module: {e:#}")))?;
    if let Some(i) = module.imports().find(|i| i.module() != WASI_P1) {
        return Err(clip(&format!(
            "The test binary imports `{}` from `{}`; only WASI preview 1 is available.",
            i.name(),
            i.module()
        )));
    }
    match module.get_export("_start") {
        Some(ExternType::Func(f)) if f.params().len() == 0 && f.results().len() == 0 => {}
        _ => return Err("The test binary has no `_start` entry point.".into()),
    }
    // Fails for a WASI name that does not exist or has the wrong signature.
    programs.linker.instantiate_pre(&module).map_err(|e| clip(&format!("The test binary's imports: {e:#}")))
}

fn clip(message: &str) -> String {
    message.chars().take(1000).collect()
}

/// The arguments that select exactly one test.
///
/// Libtest: `--nocapture`, because a failing test aborts the process
/// (`panic=abort`) and libtest's capture buffer, panic message included,
/// dies with it. `--test-threads=2`, because a single-threaded run prints
/// `test NAME ... ` before the test and `ok` after it, with the test's own
/// output in between; with more than one thread the whole line comes after
/// the test. libtest never spawns threads on wasm, so the test still runs
/// alone on the main thread.
///
/// Go: `go test` passes `-test.paniconexit0` too, so `os.Exit(0)` inside a
/// test fails it rather than ending the binary with a clean exit.
fn argv(harness: TestHarness, name: &str) -> Vec<String> {
    match harness {
        TestHarness::Libtest => {
            vec!["exercise".into(), "--exact".into(), name.into(), "--nocapture".into(), "--test-threads=2".into()]
        }
        TestHarness::GoTest => vec![
            "exercise.test".into(),
            "-test.run".into(),
            format!("^{}$", regex_quote(name)),
            "-test.v".into(),
            "-test.paniconexit0".into(),
        ],
    }
}

/// Go's `regexp.QuoteMeta`.
fn regex_quote(name: &str) -> String {
    let mut quoted = String::with_capacity(name.len());
    for c in name.chars() {
        if r"\.+*?()|[]{}^$".contains(c) {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted
}

/// Whether the harness reported this exact test as passed: libtest's
/// `test NAME ... ok`, Go's `--- PASS: NAME (0.00s)`. The report must end
/// its line, and may follow output the test left without a newline
/// (`print!("x")` puts `xtest NAME ... ok` on one line). The name is
/// delimited on both sides, so `test a ... ok` does not vouch for `a_b` or
/// `b_a`.
fn reported_pass(harness: TestHarness, name: &str, output: &str) -> bool {
    match harness {
        TestHarness::Libtest => {
            let want = format!("test {name} ... ok");
            output.lines().any(|l| l.ends_with(&want))
        }
        TestHarness::GoTest => {
            let want = format!("--- PASS: {name} (");
            output.lines().any(|l| l.contains(&want) && l.ends_with(')'))
        }
    }
}

async fn run_test(
    inner: &Inner,
    pre: &InstancePre<Host>,
    harness: TestHarness,
    name: &str,
    limit: Duration,
) -> TestRun {
    // One pipe for both streams, so a panic message lands next to the
    // prints that led up to it.
    let output = MemoryOutputPipe::new(OUTPUT_CAP);
    let mut wasi = WasiCtxBuilder::new();
    wasi.stdout(output.clone()).stderr(output.clone()).args(&argv(harness, name));
    let limits = StoreLimitsBuilder::new()
        .memory_size(inner.options.memory_limit)
        .table_elements(TABLE_ELEMENTS)
        .instances(1)
        .memories(1)
        .build();
    let mut store = Store::new(&inner.programs.engine, Host { wasi: wasi.build_p1(), limits });
    store.limiter(|h| &mut h.limits);
    store.set_epoch_deadline(ticks(limit));
    store.epoch_deadline_trap();

    let started = Instant::now();
    // Epoch interruption stops a guest that is computing; the timeout stops
    // one parked in a host call (a sleep), a couple of ticks later so a busy
    // loop still reports the epoch's trap.
    let run = async {
        let instance = pre.instantiate_async(&mut store).await?;
        let start = instance.get_typed_func::<(), ()>(&mut store, "_start")?;
        start.call_async(&mut store, ()).await
    };
    let result = tokio::time::timeout(limit + 3 * TICK, run).await;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    drop(store);

    let text = String::from_utf8_lossy(&output.contents()).into_owned();
    let shown = learner_output(harness, name, &text);
    let (clean, stopped) = match result {
        Err(_) => (false, Some(Stop::TimeLimit)),
        Ok(Ok(())) => (true, None),
        Ok(Err(e)) => match (e.downcast_ref::<I32Exit>(), e.downcast_ref::<Trap>()) {
            (Some(exit), _) => (exit.0 == 0, None),
            (_, Some(Trap::Interrupt)) => (false, Some(Stop::TimeLimit)),
            (_, Some(Trap::StackOverflow)) => (false, Some(Stop::StackOverflow)),
            // `abort()`: how a panic (libtest on this target), a failed
            // allocation or `process::abort` end a wasm32-wasip1 program. The
            // program ended itself and its output says why.
            (_, Some(Trap::UnreachableCodeReached)) => (false, None),
            (_, trap) => {
                // Out-of-bounds memory is how Rust's shadow stack overflowing
                // shows up; the output alone would not say what happened.
                let cause = match trap {
                    Some(trap) => trap.to_string(),
                    None if format!("{e:#}").contains("beyond capacity") => {
                        format!("the test printed more than {} MiB", OUTPUT_CAP >> 20)
                    }
                    None => clip(&format!("{e:#}")),
                };
                let detail = match tail(shown.as_bytes()) {
                    t if t.is_empty() => cause,
                    t => format!("{t}\n{cause}"),
                };
                (false, Some(Stop::Crashed(detail)))
            }
        },
    };
    // Decided on everything the binary printed; only what is shown is cleaned.
    let passed = clean && stopped.is_none() && reported_pass(harness, name, &text);
    TestRun { passed, output: excerpt(&shown), ms, stopped }
}

/// A test's output as the learner should see it: what the test and the code
/// under test printed, and the failure message, without the harness's own
/// framing for this test. Only framing that names this test (or, in Go, its
/// subtests) goes, so a learner's print that looks like it stays, and so
/// does anything another test would have printed. Leading and trailing
/// blank lines go too.
fn learner_output(harness: TestHarness, name: &str, text: &str) -> String {
    let mut lines = match harness {
        TestHarness::Libtest => libtest_output(name, text),
        TestHarness::GoTest => go_output(name, text),
    };
    let blank = |l: &&str| l.trim().is_empty();
    while lines.last().is_some_and(blank) {
        lines.pop();
    }
    let first = lines.iter().position(|l| !blank(l)).unwrap_or(lines.len());
    lines[first..].join("\n")
}

/// Libtest: drops `running 1 test`, the `test NAME ... ok|FAILED|ignored`
/// report (keeping the text of a partial line it was appended to), the
/// `failures:` summary and `test result:` line, and the hint to set
/// `RUST_BACKTRACE`. On `wasm32-wasip1` a failing test aborts before the
/// report and summary; they are dropped for a run that gets that far.
fn libtest_output<'a>(name: &str, text: &'a str) -> Vec<&'a str> {
    let reports = ["ok", "FAILED", "ignored"].map(|r| format!("test {name} ... {r}"));
    let listed = format!("    {name}");
    let captured = format!("---- {name} stdout ----");
    let mut out = Vec::new();
    let mut after_failures = false;
    for line in text.lines() {
        let was_after_failures = std::mem::replace(&mut after_failures, line == "failures:");
        if let Some(report) = reports.iter().find(|r| line.ends_with(r.as_str())) {
            let own = &line[..line.len() - report.len()];
            if !own.is_empty() {
                out.push(own);
            }
        } else if !(line == "running 1 test"
            || line == "failures:"
            || (was_after_failures && line == listed)
            || line == captured
            || line.starts_with("test result: ")
            || line == "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace")
        {
            out.push(line);
        }
    }
    out
}

/// `go test -v`: drops the `=== RUN|PAUSE|CONT|NAME` lines for this test and
/// its subtests, its own `--- PASS|FAIL` line, passing subtests' lines, and
/// the closing `PASS`/`FAIL`/`exit status`. Keeps failing and skipped
/// subtests' lines and every `file.go:NN: message` line from `t.Log`,
/// `t.Errorf` and the like, each one level less indented (the level the
/// dropped lines framed them with).
fn go_output<'a>(name: &str, text: &'a str) -> Vec<&'a str> {
    let ours =
        |rest: &str| rest.is_empty() || rest == name || rest.strip_prefix(name).is_some_and(|r| r.starts_with('/'));
    let own_results = ["PASS", "FAIL"].map(|r| format!("--- {r}: {name} ("));
    let mut out = Vec::new();
    let mut in_message = false;
    for line in text.lines() {
        // A partial line the test printed keeps its text.
        let event = ["=== RUN   ", "=== PAUSE ", "=== CONT  ", "=== NAME  "]
            .iter()
            .filter_map(|e| line.rfind(e).map(|at| (at, &line[at + e.len()..])))
            .find(|(_, rest)| ours(rest));
        let own_result = own_results.iter().find_map(|r| line.rfind(r.as_str())).filter(|_| line.ends_with(')'));
        if let Some(at) = event.map(|(at, _)| at).or(own_result) {
            if at > 0 {
                out.push(&line[..at]);
            }
            in_message = false;
            continue;
        }
        let indented = line.strip_prefix("    ");
        if let Some(sub) = indented.filter(|l| l.trim_start().starts_with("--- ")) {
            in_message = false;
            let result = sub.trim_start().strip_prefix("--- ").unwrap_or_default();
            if !result.starts_with(&format!("PASS: {name}/")) {
                out.push(sub);
            }
        } else if let Some(message) = indented.filter(|l| is_go_log_line(l)) {
            in_message = true;
            out.push(message);
        } else if let Some(more) = indented.filter(|l| in_message && l.starts_with("    ")) {
            out.push(more);
        } else {
            in_message = false;
            out.push(line);
        }
    }
    while let Some(last) = out.last() {
        let closing = ["PASS", "FAIL"].contains(last)
            || last.strip_prefix("exit status ").is_some_and(|n| n.parse::<i32>().is_ok())
            || last.trim().is_empty();
        if !closing {
            break;
        }
        out.pop();
    }
    out
}

/// Whether a line (with Go's indentation already removed) starts a message
/// from `t.Log`, `t.Errorf` and the like: `file.go:NN: text`.
fn is_go_log_line(line: &str) -> bool {
    let Some((place, _)) = line.split_once(": ") else { return false };
    let Some((file, number)) = place.rsplit_once(':') else { return false };
    file.ends_with(".go")
        && !file.contains(char::is_whitespace)
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
}

/// At most [`OUTPUT_TAIL`] bytes of a test's output: all of it, or its start
/// and its end. The end is where libtest's panic message and Go's `t.Errorf`
/// lines are; the start is where a Go runtime error (`fatal error: all
/// goroutines are asleep`, out of memory) puts its headline before kilobytes
/// of goroutine dumps.
fn excerpt(text: &str) -> String {
    if text.len() <= OUTPUT_TAIL {
        return text.to_owned();
    }
    let head = first_bytes(text, OUTPUT_TAIL / 4);
    let head = head.rfind('\n').map_or(head, |n| &head[..=n]);
    let omitted = |tail: usize| format!("[… {} bytes …]\n", text.len() - head.len() - tail);
    let budget = OUTPUT_TAIL - head.len() - omitted(0).len();
    let tail = last_bytes(text, budget);
    format!("{head}{}{tail}", omitted(tail.len()))
}

/// The start of `text`, at most `max` bytes, ending on a character boundary.
fn first_bytes(text: &str, max: usize) -> &str {
    let mut to = max.min(text.len());
    while !text.is_char_boundary(to) {
        to -= 1;
    }
    &text[..to]
}

/// The end of `text`, at most `max` bytes, starting on a character boundary.
fn last_bytes(text: &str, max: usize) -> &str {
    let mut from = text.len().saturating_sub(max);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_names_are_quoted_and_anchored() {
        assert_eq!(argv(TestHarness::GoTest, "TestA")[2], "^TestA$");
        assert_eq!(regex_quote("a.b*c"), r"a\.b\*c");
    }

    #[test]
    fn only_the_exact_name_counts_as_passed() {
        let out = "running 1 test\ntest add_two ... ok\n\ntest result: ok.";
        assert!(reported_pass(TestHarness::Libtest, "add_two", out));
        assert!(!reported_pass(TestHarness::Libtest, "add", out));
        assert!(!reported_pass(TestHarness::Libtest, "add_two_more", out));
        assert!(!reported_pass(TestHarness::Libtest, "two", out));
        assert!(reported_pass(TestHarness::Libtest, "t", "no newline heretest t ... ok\n"));
        assert!(!reported_pass(TestHarness::Libtest, "t", "test t ... ok then more"));
        let out = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\nPASS";
        assert!(reported_pass(TestHarness::GoTest, "TestAdd", out));
        assert!(reported_pass(TestHarness::GoTest, "TestAdd", "partial--- PASS: TestAdd (0.00s)"));
        assert!(!reported_pass(TestHarness::GoTest, "TestAd", out));
        assert!(!reported_pass(TestHarness::GoTest, "TestAddMore", out));
        assert!(!reported_pass(TestHarness::GoTest, "TestAdd", "--- FAIL: TestAdd (0.00s)"));
    }

    /// Output captured from the fixtures in `tests/fixtures/{rust,go}` (Go
    /// 1.27.1, Rust 1.98.1, wasm32-wasip1), with build paths replaced by `/build`
    /// and `/usr/local/go`.
    macro_rules! captured {
        ($name:literal) => {
            include_str!(concat!("../tests/fixtures/output/", $name, ".txt"))
        };
    }

    #[test]
    fn libtest_framing_is_removed() {
        let clean = |name, text| learner_output(TestHarness::Libtest, name, text);
        assert_eq!(clean("passes", captured!("rust_pass")), "learner output from a passing test");
        // `print!` without a newline: libtest's report lands on the same line.
        assert_eq!(
            clean("prints_then_passes", captured!("rust_pass_partial_line")),
            "and some stderr\nno newline here"
        );
        assert_eq!(
            clean("fails_an_assertion", captured!("rust_assertion")),
            "thread 'main' (1) panicked at /build/tests.rs:33:5:\n\
             assertion `left == right` failed: two and two\n  left: 4\n right: 5"
        );
        assert_eq!(
            clean("panics_in_learner_code", captured!("rust_panic")),
            "thread 'main' (1) panicked at /build/tests.rs:11:5:\n\
             index out of bounds: the len is 3 but the index is 7"
        );
        // Where panics unwind, libtest reports and summarises a failure too.
        let unwound = "\nrunning 1 test\nhello\nthread 'main' panicked at src/lib.rs:3:5:\nboom\n\
                       test t ... FAILED\n\nfailures:\n\nfailures:\n    t\n\n\
                       test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n\n";
        assert_eq!(clean("t", unwound), "hello\nthread 'main' panicked at src/lib.rs:3:5:\nboom");
        // Only this test's framing goes: a learner's look-alike stays, and so
        // would another test's report.
        let other = "running 1 test\n    t\ntest u ... ok\nrunning 2 tests\ntest t ... ok\n";
        assert_eq!(clean("t", other), "    t\ntest u ... ok\nrunning 2 tests");
    }

    #[test]
    fn go_test_framing_is_removed() {
        let clean = |name, text| learner_output(TestHarness::GoTest, name, text);
        assert_eq!(
            clean("TestLogs", captured!("go_pass_log")),
            "learner output\nexercise_test.go:37: a note from the test\nexercise_test.go:38: Add(2, 3) = 5"
        );
        assert_eq!(clean("TestFailsAnAssertion", captured!("go_errorf")), "exercise_test.go:31: Add(2, 2) = 4, want 5");
        // The failing subtest's line says which case the message is from; the
        // message's own second line keeps its indentation under it.
        assert_eq!(
            clean("TestSubtests", captured!("go_subtest")),
            "exercise_test.go:45: Add(2, 2) = 4, want 5\n    second line\n--- FAIL: TestSubtests/2+2 (0.00s)"
        );
        let panic = clean("TestPanics", captured!("go_panic"));
        assert!(
            panic.starts_with(
                "panic: runtime error: index out of range [7] with length 3 [recovered, repanicked]\n\n\
                 goroutine 7 [running]:\ntesting.tRunner.func1.2("
            ),
            "{panic}"
        );
        assert!(panic.contains("\nexercise.Nth(...)\n\t/build/exercise.go:16\n"), "{panic}");
        assert!(
            panic.ends_with(
                "\ncreated by testing.(*T).Run in goroutine 1\n\t/usr/local/go/src/testing/testing.go:2258 +0x54"
            ),
            "{panic}"
        );
        assert!(!panic.contains("--- FAIL") && !panic.contains("=== RUN"), "{panic}");
        let deadlock = clean("TestDeadlock", captured!("go_deadlock"));
        assert!(
            deadlock.starts_with("fatal error: all goroutines are asleep - deadlock!\n\ngoroutine 1"),
            "{deadlock}"
        );
        assert!(deadlock.contains("exercise.TestDeadlock(") && !deadlock.contains("=== RUN"), "{deadlock}");
        // A partial line keeps its text; a learner's `PASS` mid-output stays;
        // another test's framing would stay; the closing lines go.
        let edge = "=== RUN   TestT\nPASS\nno newline=== RUN   TestT/a\n    --- PASS: TestT/a (0.00s)\n\
                    === RUN   TestTT\n    indented by the learner\npartial--- FAIL: TestT (0.00s)\nFAIL\nexit status 1\n";
        assert_eq!(clean("TestT", edge), "PASS\nno newline\n=== RUN   TestTT\n    indented by the learner\npartial");
    }

    #[test]
    fn long_output_keeps_its_start_and_end_within_the_cap() {
        assert_eq!(last_bytes("héllo", 4), "llo");
        assert_eq!(first_bytes("héllo", 2), "h");
        assert_eq!(excerpt("short"), "short");
        let long = format!("fatal error: boom\n{}\nthe end", "goroutine dump é\n".repeat(2000));
        let got = excerpt(&long);
        assert!(got.len() <= OUTPUT_TAIL, "{}", got.len());
        assert!(got.starts_with("fatal error: boom\n") && got.ends_with("\nthe end"), "{got}");
        // The marker counts exactly what was left out.
        let (head, rest) = got.split_once("[… ").unwrap();
        let (count, tail) = rest.split_once(" bytes …]\n").unwrap();
        assert_eq!(head.len() + count.parse::<usize>().unwrap() + tail.len(), long.len());
    }
}
