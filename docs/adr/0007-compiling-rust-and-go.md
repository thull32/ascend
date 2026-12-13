# 0007. Compile Rust and Go to WebAssembly in a separate build service

- Status: accepted
- Date: 2026-12-12
- Amends: [0003](0003-client-side-code-execution.md), [0005](0005-server-side-grading.md)

## Context

The language tracks (`content/LANGUAGE_GUIDE.md`) teach Rust and Go as their communities write them, so
their exercises are judged the way a reviewer judges code: by a real compiler, the language's linter and a
test file the learner can read. The function form of 0005 (call `entry` with JSON arguments, compare the
return value) cannot express "this does not compile", "clippy flags this" or "this test hangs", and an
interpreter of either language would not be the language.

0003 runs code in the browser and 0005 grades Python and JavaScript on the server, both by running an
interpreter compiled to WebAssembly. Rust and Go need a compile step first, and compilers are large native
programs: running them on untrusted source is a different risk from running an interpreter inside Wasmtime.

A spike (Go 1.27.1, Rust 1.98.1) settled the target before any of this was built: `GOOS=wasip1
GOARCH=wasm go test -c` and `rustc --test --target wasm32-wasip1` produce test binaries that run under WASI.
Goroutines, channels, `context` timeouts, `sync`, `net/http` handlers through `httptest.NewRecorder`,
current-thread Tokio with `#[tokio::test]`, and axum handlers driven by `tower::ServiceExt::oneshot` all
worked; a warm rebuild took about 0.3 s. It also found the limits listed under Consequences.

## Decision

**Compile to `wasm32-wasip1`, run in the grader's sandbox.** A submission goes: forbid rules (regex over
the learner's file, comments removed) → build (learner's file plus the exercise's test file → a test binary
and diagnostics) → run (each test in its own instance) → verdict. It passes when every test passes, the
learner's file has no warnings and no forbid rule matched. The run happens in the same Wasmtime sandbox
that grades Python and JavaScript, with the same isolation: no preopened files, no environment, no network,
a memory limit and an epoch deadline. One sandbox for every language means one thing to harden.

**The builder is its own service** (`crates/builder`, `ascend-builder`, `ops/builder/Dockerfile`). It is
the least trusted piece and is built to have nothing worth taking: no database URL, no API keys, no public
domain, only its bearer token (`BUILDER_TOKEN`), checked before a request body is parsed. Its only product
is wasm bytes and diagnostics; the grader validates the module (size cap, WASI preview 1 imports only),
compiles it itself and never loads precompiled code from it. Each job runs in a fresh directory with an
unguessable name, removed afterwards, as the service's own unprivileged user (uid 10001 in the image), with
a cleared environment, Go's proxy off, `RLIMIT_DATA` of 2 GiB per toolchain process and a 30 s deadline
after which the job's whole process group is killed. Files are capped at 64 KiB, the binary at 32 MiB,
diagnostics at 100. Nothing the learner writes runs at compile time: there are no build scripts or
proc-macro crates of their own, and Go runs neither cgo nor `go generate`.

What compile-time file reading remains is `include_str!`/`include_bytes!` in Rust and `//go:embed` in Go
(which only reaches the job's own directory). `include_str!` can read any file the service user can read:
the toolchains, the prepared workspace, `/etc/passwd`. None of that is secret. The token is in the
service's environment, and the service marks itself non-dumpable, so its `/proc/<pid>/environ` is not
readable by the toolchain processes it starts.

**No cargo per job; blessed dependencies prebuilt.** `scripts/builder-toolchains.sh` prepares a workspace
once (in the image, or `make builder` locally): the blessed crates (tokio, axum, tower, serde, thiserror,
anyhow and a few more; `crates/builder/toolchain/rust/Cargo.lock`) built for `wasm32-wasip1`, Go's module
and build caches warm for `wasip1/wasm` with `golang.org/x/sync` and `go-cmp`, and a pinned staticcheck. A
Rust job calls `clippy-driver` on the learner's file as crate `exercise` (edition 2024) with `--extern`
paths recorded at preparation, then `rustc --test` on the test file with its lints capped. No lock, no
registry, no resolution, and nothing but the learner's crate to compile. A Go job is `go test -c` with the
prepared caches, `-trimpath`, and `go vet` plus staticcheck in parallel. Measured warm on a 32-thread Ryzen
9 9950X3D: Rust 75 ms for a trivial exercise and 363 ms with tokio and axum (0.4 and 0.64 MB of wasm); Go
136 ms trivial and 254 ms with `net/http`, errgroup and go-cmp (5.2 and 11.6 to 13.9 MB). A build that
fails returns in 15 to 60 ms.

**Lints are part of the grade.** The learner's file is compiled with `-W` for `clippy::all`, `unused`
and `nonstandard_style` plus any lints the exercise names; Go gets `go vet` and staticcheck's default
checks. Any warning in the learner's file fails the `lint` check. A "make it idiomatic" exercise is one
whose tests already pass and whose lints do not.

The learner's file may not switch the judge off, so every `allow` or `expect` attribute in it (outer or
inner, with or without a reason, through `cfg_attr`, or built by the learner's own `macro_rules!`) is a
warning of its own, `lint_silenced`, as is every staticcheck `//lint:ignore` and `//lint:file-ignore`
directive (`go vet` has none; `//nolint` is golangci-lint's and neither tool reads it). The Rust ones come
from the compiler, not a text search: a second, check-only run beside the build forbids the same lints
(`-F`, plus `-F warnings`), so rustc reports each conflicting `allow` with its exact place (E0453, or
`forbidden_lint_groups` for a group), and the builder keeps those in the learner's file reached only
through macros defined there.

The first version used `--force-warn` instead, which overrides every `allow`, including those a macro's
author puts inside its expansion: `tokio::select!` binds each branch's pattern a second time under
`#[allow(unused_variables)]`, so a correct `res = conn.read_buf(&mut buf) => match res? {..}` reported
`unused variable: res`, which a learner could not fix. Telling those apart in the diagnostic was not
possible: its span is the learner's own `res`, with no expansion recorded. With `-W` such `allow`s work as
in any project. Code a learner's own `macro_rules!` generates is linted as clippy lints it anywhere:
rustc's lints fire in it, while clippy skips most of its lints inside macro expansions (as `cargo clippy`
does, and as before).

**One fresh instance per test.** `wasm32-wasip1` is `panic=abort`: libtest cannot catch a failing
assertion, so the first failure would end the process and every later test with it. The grader runs each
named test in its own instance of the one compiled module (`--exact NAME` for libtest, `-test.run ^NAME$`
for Go) and passes it only if the process exits 0 *and* the framework printed that test's own pass line.
A fresh instance also means no test sees state another left behind, and a test that deadlocks or spins only
fails itself. Instantiating and running a trivial test costs 0.1 to 0.3 ms (Rust) and 1.5 to 3 ms (Go); a
six-test job takes 65 ms (Rust) and about 0.9 s (Go, mostly compiling the module).

**Winch compiles these modules.** Interpreters are compiled once at boot; a test binary is compiled on
every submission, and a Go one is megabytes of code. Cranelift took 2.1 s for a 9.1 MB Go binary and
0.15 s for a 4.3 MB Rust one (two cores); Winch, Wasmtime's baseline compiler, takes 0.50 s and 0.04 s on
one thread. Its code is slower, which does not matter for tests that run for milliseconds. Winch is Tier 1
on x86_64 only.

**No browser-side run** for Rust and Go. The browser shows the test file and the server's results; there
is no instant local feedback as in 0003.

**Deployment.** `builder` is a Railway service of its own (`.railway/railway.ts`, switch `LANGUAGES`),
reached on the private network through `BUILDER_URL`. Development and CI run the builder in-process from a
prepared directory (`BUILDER_DIR`, default `runtimes/builder`). With neither, Rust and Go exercises answer
"not available on this server" and everything else works.

## Alternatives considered

- **Containers or microVMs per run (gVisor, Firecracker, Judge0), compiling and running natively.**
  Threads, sockets and files would work, but 0005's reasons stand: the platform offers neither the
  privileges nor nested virtualisation, images per language, seconds of start-up, and a second sandbox to
  keep correct next to Wasmtime.
- **Compiling inside the grader.** One service fewer, but compilers on untrusted source would then run
  beside the grader's token and the runtimes the API trusts. A compiler bug, or a file it can be made to
  read, should find nothing; the grader also scales on CPU-bound runs, the builder on compile bursts.
- **A hosted playground API (the Rust and Go playgrounds, Compiler Explorer).** No toolchains to run, but
  no service level, rate limits outside our control, every learner's code sent to a third party, and the
  blessed dependencies and lint configuration would be theirs, not ours.
- **Running rustc in the browser** (compiled to WebAssembly, as some playgrounds do). Free per run, but
  tens of megabytes to download, slow, no clippy or staticcheck to speak of, and, like 0003, a result the
  server cannot vouch for.
- **`cargo build` / `go build` per job with a registry mirror.** Simpler to write, but each job resolves
  and locks dependencies, touches a registry or proxy, runs build scripts, and takes seconds rather than
  hundreds of milliseconds. Prebuilding the blessed set once removes all of that.

## Consequences

- **What the sandbox cannot do.** Tests run with no OS threads (`std::thread::spawn` fails at run time;
  Go has one processor), no real sockets, no files, no environment and no subprocesses, so there is no Go
  race detector and no multi-threaded Tokio runtime. Go's `net` on `wasip1` is an in-process fake network
  (`net/net_fake.go`), so `httptest.NewServer` with a real client works between a test's goroutines and
  nothing outside the process is reachable (`crates/core/tests/sandbox_network.rs` pins this); Rust's
  `std::net` reports "operation not supported". Only the blessed dependencies exist. Lessons teach threads,
  the race detector, sockets and databases in prose with measured output; each track's capstone, built on
  the learner's own machine (a Tokio, axum and Postgres service for Rust), is where they are practised.
- **Forgery.** The verdict is the test framework's, and the framework runs inside the learner's binary.
  Code that prints `test NAME ... ok` (or `--- PASS: NAME`) and exits 0 itself passes that test. Every
  accident (a crash, an early exit, a filter that matches nothing) still fails; only deliberate forgery
  succeeds, and as in 0003 it cheats only the forger. Making it impossible needs the test harness outside
  the learner's module (a separate wasm component calling into theirs), which these toolchains do not offer
  for ordinary test files.
- **Cross-job isolation is incomplete.** Toolchain processes of every job run as the same user. While two
  builds overlap, Rust's `include_str!("/proc/<pid>/cwd/src/lib.rs")` in one can read the other compiler's
  working directory, which is another learner's in-flight source. Production runs one build at a time
  (`BUILDER_SLOTS=1`), which removes the overlap; a build takes 0.1 to 0.4 s, so capacity comes from
  replicas, not slots.
- **Cost.** One more always-on service holding the toolchains. The image is 1.84 GB, almost all of it the
  Rust toolchain and the prepared workspace (about 300 MB). Each graded submission costs a build (tenths
  of a second of a core) and, for Go, about half a second of Winch compilation in the grader.
- **Pinned toolchains.** The Rust and Go in the image are exactly the versions in
  `crates/builder/toolchain/rust-version` and `go-version` (the image build fails otherwise), and the
  blessed crates' lockfile is beside them. CI installs the same versions beside its `stable` Rust and uses
  them for everything learners see: the builder's workspace (so reference solutions are graded as in
  production, and each starter is checked to fail), lesson code blocks and the starters' formatting. The
  repository's own code is built and linted with `stable`. Bumps are deliberate (`docs/RUNBOOK.md`,
  "Bumping the learner toolchain"): lessons quote compiler output, and clippy gains lints.
- **Cargo's layout is not relied on.** The workspace records cargo's JSON artifact messages, and the
  builder takes every library path from them (Cargo 1.100 moved intermediate artifacts to a directory
  per build unit), so a newer cargo preparing the workspace needs no change here.
- **Formatting is checked in CI** (`scripts/check_program_exercises.py`): starters, test files and
  solutions are rustfmt and gofmt clean, because the learner reads them.

## Revisit when

- Raising `BUILDER_SLOTS` above 1: first give each job its own uid, mount `/proc` with `hidepid`, or
  confine the toolchains with Landlock, so one job cannot read another's directory.
- Deploying on aarch64: Winch is Tier 1 on x86_64 only; check its status there or use Cranelift.
- An exercise needs a crate or module outside the blessed set, threads, or sockets: weigh extending the
  workspace (and the image) against keeping the practice in the capstone.
- The component model makes it practical to keep the test harness outside the learner's module: that
  closes the forgery gap.
