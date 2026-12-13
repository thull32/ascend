---
slug: shipping-binaries
title: "Shipping binaries: static linking, small images, cross-compilation and the release profile"
description: Know what cargo build --release actually produces and needs at run time, choose between glibc and musl, distroless and scratch with measured sizes, set a release profile for shipping (LTO, strip, panic strategy, split debug info) by what each setting costs, cross-compile without surprises from C dependencies, and stamp every binary with what it was built from.
minutes: 45
difficulty: hard
tags: [rust, deployment, docker, musl, cross-compilation, release-profile, languages]
---
A Python service ships as an environment, not an artifact. The Dockerfile is the shape everyone recognises:

```text
FROM python:3.13-slim
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
COPY . .
CMD ["gunicorn", "app:app", "--bind", "0.0.0.0:8080"]
```

The interpreter, the virtual environment and the source travel together, because all three are needed at run time. Carry that model to Rust and the first Dockerfile looks like this, built here for the small axum service this lesson uses throughout (two routes, a SIGTERM handler, nothing else):

```text
FROM rust:1.98-alpine
WORKDIR /app
COPY . .
RUN cargo build --release
EXPOSE 8080
CMD ["./target/release/tiny"]
```

It works. Measured with Docker 29.8.1 on a 32-thread Ryzen 9 9950X3D under WSL2:

| | Naive single stage |
|---|---|
| Image size | 1.61 GB on disk, 402 MB compressed |
| Clean build | 35.5 s |
| Rebuild after a one-line change to `main.rs` | 29.4 s: every dependency recompiled |
| What runs in production | the compiler, Cargo, the registry cache, the source and `target/`, as root |

A reviewer's comments:

1. **The runtime needs one file.** A Rust build's output is a native executable; the toolchain, the source and the 1.6 GB around it are build inputs, and shipping them ships an attack surface and a pull time.
2. **`COPY . .` before `cargo build` throws away the dependency cache.** Any change to any file invalidates the layer that compiles every crate, which for this two-route service is half a minute and for a real one is many.
3. **Root, and a shell.** Nothing in the container needs either.
4. **Nobody has asked what the binary needs at run time**, which is the question this lesson starts from.

This repository's own build is the worked example throughout. The case-study lesson [Build and deploy](/learn/case-study-ascend/shipping/build-and-deploy) already walks its Dockerfile stage by stage, cargo-chef's layer caching, the distroless runtime, the digest pins with Dependabot, and the memory it saved by sizing threads and arenas; this lesson does not repeat that. It goes underneath: what the Rust toolchain produces, what each choice costs, measured on a small service where every number can be reproduced.

## What `cargo build --release` produces

Build the service and ask the operating system what it is:

```text
$ cargo build --release
$ ls -l target/release/tiny
-rwxr-xr-x 2 tristan tristan 1877760 Dec 13 02:04 target/release/tiny
$ file target/release/tiny
target/release/tiny: ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), dynamically linked, interpreter /lib64/ld-linux-x86-64.so.2, for GNU/Linux 3.2.0, BuildID[sha1]=044f5b2e29f0a4421e8115e0cb53a2743c854d88, not stripped
$ ldd target/release/tiny
	linux-vdso.so.1 (0x00007e6a74daa000)
	libgcc_s.so.1 => /lib/x86_64-linux-gnu/libgcc_s.so.1 (0x00007e6a74c2d000)
	libm.so.6 => /lib/x86_64-linux-gnu/libm.so.6 (0x00007e6a74b44000)
	libc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x00007e6a74800000)
	/lib64/ld-linux-x86-64.so.2 (0x00007e6a74dac000)
```

Every Rust crate in the dependency tree, the standard library included, is linked statically into those 1.8 MB. What is left dynamic is the C runtime: glibc (`libc`, `libm`, the loader) and `libgcc_s` for unwinding. So a default Rust binary runs on any Linux whose glibc is at least as new as the one it was linked against (here Ubuntu 24.04's 2.39), which is why the image that runs it needs glibc and nothing else Rust-specific. The usual extra run-time dependency in other ecosystems is OpenSSL, and the Rust ecosystem mostly avoids it by choosing **rustls**, a TLS stack in Rust, through each client crate's features. This repository does, for the database driver and for its HTTP client:

```toml repo:Cargo.toml
sea-orm = { version = "2.0", features = ["sqlx-postgres", "runtime-tokio-rustls", "macros", "with-uuid", "with-chrono", "with-json"] }
```

```toml repo:Cargo.toml
reqwest = { version = "0.13", default-features = false, features = ["json", "stream", "rustls"] }
```

`default-features = false` keeps that choice explicit. Defaults move: reqwest 0.12's `default-tls` feature meant native TLS (OpenSSL on Linux), and 0.13's means rustls. And because features unify across the dependency graph (the lesson on [workspaces and features](/learn/rust/tooling-and-production/cargo-workspaces-and-features)), one crate anywhere that enables `native-tls` links OpenSSL into the whole binary; `cargo tree -i openssl-sys` is the check. Note what rustls does not remove: its default cryptography provider, `aws-lc-rs`, builds a C library (`aws-lc-sys`) from source, and so does `ring`. No shared library to install at run time, but a C compiler is needed at build time, which comes back under cross-compilation.

### Static: musl, or glibc with `crt-static`

The `x86_64-unknown-linux-musl` target links musl, a small C library, statically. In a private toolchain with that target added:

```text
$ cargo build --release --target x86_64-unknown-linux-musl
$ file target/x86_64-unknown-linux-musl/release/tiny
target/x86_64-unknown-linux-musl/release/tiny: ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), static-pie linked, BuildID[sha1]=30ebcb8da0186c4f2fd190393ca40d3c9c6fec92, not stripped
$ ldd target/x86_64-unknown-linux-musl/release/tiny
	statically linked
```

1.91 MB, or 1.39 MB stripped, and it runs on any x86-64 Linux kernel with nothing else present, which is what makes a `FROM scratch` image possible. The other route keeps glibc and links it statically with `RUSTFLAGS="-C target-feature=+crt-static"` on the gnu target (2.95 MB here). glibc does not really support that: the binary carries its own warning, and `strings` on a static build of a program that resolves a hostname shows it:

```rust
use std::net::ToSocketAddrs;

fn main() {
    let addrs: Vec<_> = "localhost:5432".to_socket_addrs().unwrap().collect();
    println!("{addrs:?}");
}
```

```text
$ strings resolve | grep "statically linked"
Using 'getaddrinfo' in statically linked applications requires at runtime the shared libraries from the glibc version used for linking
Using 'gethostbyname2_r' in statically linked applications requires at runtime the shared libraries from the glibc version used for linking
[... four more: getpwuid_r, getservbyname_r, dlopen, dlmopen ...]
```

DNS resolution goes through glibc's NSS plug-ins, which are loaded dynamically even from a "static" binary. For a service that connects to `postgres.railway.internal` by name, static glibc is the worst of both: large, and still dependent on the host's libraries.

musl's catch is its allocator. The same allocation-heavy program (short-lived buffers of 16 to 512 bytes, two million per thread), built for both targets and run three times each:

| Allocator | 1 thread | 4 threads |
|---|---|---|
| glibc malloc (gnu target) | 31 to 33 ns per allocation | 34 to 37 ns |
| musl's malloc (musl target) | 74 to 80 ns | 1,595 to 2,653 ns (six runs) |
| mimalloc on musl (`#[global_allocator]`, built in `rust:1.98-alpine`) | 15 ns | 15 to 16 ns |

musl's allocator is about 2.4 times slower on one thread and fifty to seventy times slower when four threads allocate at once; a Tokio service allocates on every worker. Services that ship musl binaries switch allocators, which is two lines:

```rust fragment
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
```

jemalloc (`tikv-jemallocator`) is the other common choice. Both are C libraries, so they need a C compiler for the target: building the line above for musl on this Ubuntu host failed with `failed to find tool "x86_64-linux-musl-gcc"`, and the numbers in the table come from building inside the official `rust:1.98-alpine` image, whose native C compiler targets musl. Measure with your own allocation pattern before and after (the lesson on [performance and profiling](/learn/rust/tooling-and-production/performance-and-profiling) covers how), and on glibc, look at arenas before switching: this repository's `MALLOC_ARENA_MAX` setting, quoted below, is the glibc-side counterpart.

## The image

Four images of the same service, the first with the default-profile glibc binary stripped (1.29 MB), the others with the stripped musl one (1.39 MB):

| Base | On disk | Compressed | Contains | Shell | Runs as |
|---|---|---|---|---|---|
| `gcr.io/distroless/cc-debian13:nonroot` | 44.8 MB | 11.3 MB | glibc, `libgcc_s`, `libstdc++`, OpenSSL 3, CA certificates, tzdata, `/etc/passwd` | no | `nonroot` |
| `scratch` | 2.04 MB | 0.64 MB | your binary | no | whatever `USER` says (65534 here) |
| `alpine:3` | 15.0 MB | 4.5 MB | musl, BusyBox, `apk` | yes | `nobody` |
| `debian:trixie-slim` | 119 MB | 30.4 MB | glibc, coreutils, `apt` | yes | `nobody` |

Size is the least of the differences. What matters is what a process in the image can find:

- **CA certificates.** An outbound HTTPS call needs a root store. distroless ships one; `scratch` has nothing, so a client using the system store fails at the first TLS handshake unless you copy `/etc/ssl/certs/ca-certificates.crt` in or compile roots into the binary (the `webpki-roots` crate).
- **Time zones.** Converting to a named zone needs tzdata on disk, unless a crate embeds it. distroless has it, `scratch` does not.
- **A user.** `scratch` has no `/etc/passwd`, so `USER 65534:65534` must be numeric; distroless's `:nonroot` tag gives you a named one.
- **A shell.** distroless and `scratch` have none, so `docker exec … sh` fails. That is the point (nothing for an attacker to run either) and the cost: debugging is logs, health endpoints and running the same image locally.

This repository's runtime stage is distroless, pinned by digest, and non-root:

```text repo:Dockerfile
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:54df941ed0d06a1bd95ef5e0ce391fd8d9f94b64782dc9a60062727849ee3f97 AS runtime
COPY --from=builder /ascend-api /usr/local/bin/ascend-api
```

```text repo:Dockerfile
USER nonroot
ENTRYPOINT ["/usr/local/bin/ascend-api"]
```

This course's default for a Rust service is the same: **glibc plus distroless `cc`**, because it keeps glibc's allocator and DNS behaviour, has certificates and time zones, and costs 11 MB compressed. Choose **musl plus `scratch`** when the image size or the "nothing but the binary" property is worth an allocator swap and a certificate decision, as it often is for a CLI or a sidecar. Choose **slim or alpine** only when something in the container genuinely needs a shell or a package manager at run time.

The naive Dockerfile's fix is a multi-stage build: compile in one stage, copy the one file into the runtime stage. With BuildKit cache mounts for the registry and `target/`, the same service built in 25.4 s clean and 7.3 s after a one-line change, into a 2.66 MB `scratch` image. Cache mounts live on the builder machine, so CI runners that start empty need the other technique, cargo-chef, which caches the compiled dependencies as an ordinary image layer; this repository uses it, and its Dockerfile states the result:

```text repo:Dockerfile
# Dependency layers are reused across deploys unless Cargo.lock changes, so
# a content-only change rebuilds in about a minute.
```

### PID 1 and SIGTERM

In a container your binary is PID 1, and the kernel gives PID 1 no default action for SIGTERM: a signal it has no handler for is ignored. `docker stop` sends SIGTERM, waits ten seconds, and then sends SIGKILL. The service above installs a handler and drains:

```rust
async fn terminated() {
    let mut term = signal(SignalKind::terminate()).expect("installing a SIGTERM handler");
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}
```

| Binary | `docker stop` took | Exit status |
|---|---|---|
| Handles SIGTERM, drains with `with_graceful_shutdown` | 0.52 s | 0 |
| Same service, handling only Ctrl-C | 10.48 s | 137 (SIGKILL) |

The second binary never saw a shutdown at all: every deploy would cost ten seconds and drop every request in flight. The lesson on [configuration and start-up](/learn/rust/services-in-rust/configuration-and-startup) builds the full drain sequence; this repository's version is `serve::shutdown_signal` in `crates/api/src/serve.rs`, and the case study measures what a platform's draining window does to it.

## Embedding assets and stamping the build

A Rust binary can carry its files. `include_str!` and `include_bytes!` embed one file at compile time; the `include_dir` crate embeds a directory tree; `rust-embed` does the same with an option to read from disk in debug builds. This repository embeds both its curriculum and its built SPA, which ADR 0001 records as the decision:

```text repo:docs/adr/0001-rust-monolith-with-embedded-content.md
Ship a single Rust (Axum + SeaORM) binary that serves the JSON API and the built React SPA, with the
curriculum compiled in via `include_dir!`. PostgreSQL is the only stateful dependency.
```

```rust repo:crates/api/src/app.rs
static WEB_DIST: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../web/dist");
```

The trade-offs are the ADR's consequences: a content change is a deploy, the artifact cannot be missing a file, and the build can validate everything it embeds. Embedded bytes live in the binary's read-only data, so they are paged in from the file on demand and shared between processes rather than held as heap. Two costs: every embedded byte is compiled into the crate and linked on each build, and Cargo does not know which files a macro read unless a `build.rs` says `rerun-if-changed` (the case study tells that bug's story).

The same compile-time mechanism stamps the build. `env!("NAME")` reads a variable while compiling and fails the build if it is missing; `option_env!` gives an `Option<&'static str>`. Both run in `const` context, so the result costs nothing at run time:

```rust repo:crates/api/src/build_info.rs
pub const BUILD_ID: &str = match option_env!("ASCEND_BUILD_ID") {
    Some(id) if !id.is_empty() => id,
    _ => concat!("dev-", env!("CARGO_PKG_VERSION")),
};
```

The `!id.is_empty()` guard is not decoration. The Dockerfile feeds the variable from a build argument whose default is the empty string, so a build without it compiles with `Some("")`, not `None`:

```text repo:Dockerfile
ARG RAILWAY_GIT_COMMIT_SHA=""
ENV ASCEND_BUILD_ID=${RAILWAY_GIT_COMMIT_SHA}
```

Cargo records every variable `env!` and `option_env!` read, so changing one rebuilds only the crate that read it (in the service above, `GIT_COMMIT=3f9c2ab41d07 cargo build --release` recompiled one crate in 0.6 s, and `/version` answered `3f9c2ab41d07`). Crates such as `vergen` generate the whole set (commit, dirty flag, timestamp, rustc version) from a `build.rs`; the hand-written `const` above is enough for most services, and the exercise below is that `const`.

**Reproducible builds** let anyone rebuild your commit and get the same bytes, which is what makes a signature or an SBOM mean something. Three things matter in Rust. `cargo build --locked` fails instead of quietly updating `Cargo.lock`. `--remap-path-prefix` removes build-machine paths: the service built in two different directories here produced identical binaries, but each contained 101 strings with this machine's home directory in them (panic locations in registry crates), and `RUSTFLAGS="--remap-path-prefix=$HOME/.cargo/registry/src=/cargo"` took that to zero. `SOURCE_DATE_EPOCH` fixes timestamps for the tools that embed one; rustc itself embeds none, so it matters for build scripts and packaging.

## Cross-compilation

`rustup target add aarch64-unknown-linux-gnu` installs the standard library for another target. Compiling is then the easy part; linking is where it fails. In a private toolchain, for the service above:

```text
$ cargo build --release --target aarch64-unknown-linux-gnu
error: linking with `cc` failed: exit status: 1
  [... the full linker command line cut ...]
  = note: rust-lld: error: --fix-cortex-a53-843419 is only supported on AArch64
          collect2: error: ld returned 1 exit status
```

The host's `cc` drives an x86-64 link. You need a linker for the target and, for the gnu target, the target's glibc to link against. For a pure-Rust program on the musl target, Rust's own `rust-lld` and the target's bundled C runtime are enough:

```text
$ CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
    cargo build --release --target aarch64-unknown-linux-musl
$ file target/aarch64-unknown-linux-musl/release/tiny
target/aarch64-unknown-linux-musl/release/tiny: ELF 64-bit LSB executable, ARM aarch64, version 1 (SYSV), statically linked, stripped
```

(Built, 1.29 MB stripped, and not run: this machine has no arm64 emulation, and `docker run --platform linux/arm64` answered `exec /tiny: exec format error`.) Then add one C dependency, `ring`, and the same command fails in its build script:

```text
error: failed to run custom build command for `ring v0.17.14`
  error occurred in cc-rs: failed to find tool "aarch64-linux-musl-gcc": No such file or directory (os error 2)
```

That is the general rule: **cross-compiling Rust is easy until a `-sys` crate or a `cc` build script needs a C cross-compiler and the target's headers.** `rustls`'s default provider, mimalloc, jemalloc, SQLite and OpenSSL are all in that set. Two tools make it routine. **`cross`** ("Zero setup" cross compilation and "cross testing" of Rust crates) runs Cargo inside a container image that already holds the target's C toolchain and libraries, and runs `cross test` under QEMU. **`cargo-zigbuild`** ("Compile Cargo project with zig as linker") uses Zig's bundled C compiler and libc headers as the cross toolchain, and lets you pick the oldest glibc to link against with a target suffix such as `aarch64-unknown-linux-gnu.2.17`. The third option, often the simplest in CI, is a native build: an arm64 runner, or Docker Buildx with one builder per platform.

## The release profile for shipping

The [performance lesson](/learn/rust/tooling-and-production/performance-and-profiling) owns profiles for speed. For shipping, the question is size and what failure looks like. Each step below adds one setting to the previous one; every build is a clean build of the same service, dependencies included, with `-j 8`:

| Profile | Binary | Clean build |
|---|---|---|
| default `release` | 1,877,760 B | 12.5 s |
| `strip = true` | 1,290,512 B (-31%) | 10.2 s |
| `+ lto = "fat"`, `codegen-units = 1` | 962,552 B (-25%) | 17.7 s |
| `+ opt-level = "s"` | 808,048 B (-16%) | 14.8 s |
| `+ opt-level = "z"` | 789,080 B (-2%) | 19.6 s |
| `+ panic = "abort"` | 706,744 B (-10%) | 18.2 s |

Size is not free. The same three opt-levels on a JSON round trip of a small job record (serialise and parse with `serde_json`, LTO on, three runs each):

| `opt-level` | Binary | Time per round trip |
|---|---|---|
| `3` | 498,808 B | 502 to 558 ns |
| `"s"` | 450,136 B | 669 to 678 ns |
| `"z"` | 456,488 B | 998 to 1,038 ns |

Where it stops being worth it: **`strip` and LTO are the whole win for a service.** Together they took 49% off at no run-time cost, and LTO usually makes the code faster too. `opt-level = "s"` bought another 16% of a megabyte for a third more time per request, and `"z"` bought 2% more for twice the time (and on the JSON benchmark it was not even smaller than `"s"`). In an 11 MB distroless image a few hundred kilobytes are noise; `"s"` and `"z"` are for embedded targets, WebAssembly shipped to browsers, and CLIs downloaded by the million. This repository's profile makes exactly the service choice:

```toml repo:Cargo.toml
[profile.release]
lto = "thin"
codegen-units = 1
opt-level = 3
strip = true
```

(`lto = "thin"` gets most of fat LTO's benefit for less link time.) **`cargo bloat`** answers "what is in my binary?": on this service, with cargo-bloat 0.12.1, it attributed the 855 KiB of code to `std` (46.6%: formatting, I/O, threads, and the panic and backtrace machinery every binary carries), `tokio` (17.3%), `hyper` (13.1%) and `axum` (6.5%). The well-known `min-sized-rust` repository collects the further steps (rebuilding `std` with `-Z build-std`, `panic_immediate_abort`), all nightly-only and all past the point that matters for a server.

### `panic = "abort"`

It saved 10% above, by removing the unwinding tables and landing pads. What it changes is larger than the size. With unwinding, a panic in one axum handler ends that task: Tokio catches it at the task boundary, the connection is dropped, and every other request carries on. With `abort`, the panic hook prints and the process dies, taking every in-flight request with it; `catch_unwind` catches nothing, and destructors do not run. The lesson on [errors as values](/learn/rust/errors-and-types/errors-as-values) traces both paths and measures them. A service wants `abort` when it would rather restart than run with state a panic may have half-updated, and when the orchestrator restarts it in seconds; it wants `unwind`, as this repository keeps, when one bad request must not cost all the others. Decide per service, and write the decision next to the profile.

### Symbols and line numbers in production

A stripped binary's backtrace names functions but not files and lines, and a binary with full debug info is many times larger. The production answer is to build with debug info and ship it separately. With `debug = "line-tables-only"` (only what a backtrace needs) and the usual `objcopy` split, a small program that panics on a bad `PORT`:

```text
$ objcopy --only-keep-debug pl-lines pl-lines.debug
$ objcopy --strip-debug --add-gnu-debuglink=pl-lines.debug pl-lines pl-shipped
```

| Binary | Size | `RUST_BACKTRACE=1` shows |
|---|---|---|
| default release | 462,648 B | `3: pl::parse_port`, no file or line |
| `line-tables-only`, unsplit | 4,517,240 B | `parse_port at ./src/main.rs:3:17` |
| split: shipped binary, `.debug` file beside it | 460,760 B | `parse_port at ./src/main.rs:3:17` |
| the same binary moved away from its `.debug` file | 460,760 B | `3: pl::parse_port`, no file or line |

The shipped binary is no larger than the default and gives full line numbers wherever its debug file is present, which in practice means: keep the `.debug` file for each build id in artifact storage and symbolicate crash reports offline, or put it in the debugging image only. Cargo's own `split-debuginfo = "packed"` writes a `.dwp` beside the binary, but on this service it still left 8.6 MB in the binary, because the standard library's prebuilt debug info is not split, so the `objcopy` route is the one that delivers the small binary.

## Running in production: what the runtime sees

Tokio's multi-threaded runtime starts one worker per CPU, and its `Builder::worker_threads` documentation says the default comes from `std::thread::available_parallelism`, overridable with `TOKIO_WORKER_THREADS`. `available_parallelism` reads the cgroup CPU quota on Linux, so a container limit works when the platform sets one. The same binary, started by the service above:

```text
$ docker run -d --name author45-run-scratch --cpus 2 -p 127.0.0.1:47112:8080 author45-tiny-scratch
$ docker logs author45-run-scratch
listening on 0.0.0.0:8080, build dev, 2 Tokio workers, available_parallelism = Ok(2)
$ docker run -d --name author45-run-alpine -p 127.0.0.1:47114:8080 author45-tiny-alpine
$ docker logs author45-run-alpine
listening on 0.0.0.0:8080, build dev, 32 Tokio workers, available_parallelism = Ok(32)
```

Both images hold the same musl binary. Idle, the 2-worker process used 0.6 MB (`docker stats`) and the 32-worker one 2.7 MB. The trap is a platform whose quota is far above what you pay for or need. This repository found it:

```typescript repo:.railway/railway.ts
  // Railway reports its 24-vCPU limit as the CPU count, so by default the
  // runtime starts 24 worker threads and glibc up to 8 malloc arenas per
  // core, memory that is billed whether or not anything runs on it. Two
  // workers carry far more traffic than Ascend has.
  const sized = { TOKIO_WORKER_THREADS: "2", MALLOC_ARENA_MAX: "2" };
```

Set both from what the service needs, not what the host advertises, and print them at start-up as the service above does, so the log answers the question before anyone asks. Health checks, readiness and the drain are the services module's subject; zero-downtime deploys, in which the platform starts the new version, waits for its readiness probe and only then drains the old one, are traced in the case study.

## Supply chain: what the binary contains

The lesson on [workspaces and features](/learn/rust/tooling-and-production/cargo-workspaces-and-features) covers `cargo audit` in CI against `Cargo.lock`. The binary needs the same answer after it has left the repository: which crate versions are inside the thing running in production? **`cargo auditable`** builds with the dependency list embedded in a section of the binary ("under 4kB even on large dependency trees", per its documentation), and `cargo audit bin`, Trivy, Grype and Syft can read it from the deployed binary or image. A software bill of materials (SBOM, generated with a tool such as `cargo cyclonedx` or from the image by Syft) and a signature on the image (Sigstore's `cosign`) complete the chain: what is in it, and who built it.

## What the community settled on, and where it still argues

Settled: multi-stage builds with the toolchain left behind; a dependency-caching layer (cargo-chef or the equivalent); rustls over OpenSSL for new services; `strip = true` and LTO in the release profile; non-root, minimal runtime images pinned by digest; and the build's identity compiled into the binary and reported by an endpoint.

Live arguments:

- **musl or glibc.** The musl camp values one static file that runs anywhere and `FROM scratch`; the glibc camp points at the allocator numbers above and at a decade of musl DNS and performance surprises. This course's position: glibc and distroless for services; musl with mimalloc or jemalloc when a static binary is the requirement, with the allocator change measured, never musl's malloc under a multi-threaded runtime.
- **`panic = "abort"` in services.** One side wants a panic to be fatal and visible; the other wants per-request isolation. Position: keep `unwind` for request-serving processes where one bad input should not drop every connection, and treat every panic as a bug to fix, with a hook that reports it; use `abort` for workers whose state cannot be trusted after a panic.
- **distroless or `scratch`.** Both are fine; distroless's certificates, time zones and user are worth 11 MB to most teams.

## When to break the rule

- **Ship a shell** in a debugging variant of the image (distroless publishes `:debug` tags with BusyBox), never in the one that serves traffic.
- **Use `opt-level = "z"` and `panic = "abort"`** for WebAssembly modules shipped to browsers and for embedded targets, where every kilobyte is downloaded or flashed.
- **Static glibc** only for programs that never resolve a hostname, look up a user or load a plug-in.
- **Skip cross-compilation** and build natively per architecture when C dependencies make the cross toolchain more work than an arm64 CI runner.

## How it fails in production

**Symptom: the container exits at once with `exec /app: no such file or directory`, though the file is there.** Diagnosis: a glibc-linked binary in `scratch` or alpine: the "missing file" is the dynamic loader `/lib64/ld-linux-x86-64.so.2` named in the binary's header (`file` shows it). Fix: build for musl, or use a base with glibc (distroless `cc`, slim).

**Symptom: every deploy takes ten seconds longer than it should, and clients see connection resets during it.** Diagnosis: the binary is PID 1 and has no SIGTERM handler, so it ignores the signal and is SIGKILLed after the grace period (the 10.48 s and exit 137 above). Fix: handle SIGTERM and drain, as above; for a binary you cannot change, run it under a minimal init (`docker run --init`, `tini`).

**Symptom: after moving to a static musl build, p99 latency doubles and CPU rises, with no code change.** Diagnosis: musl's allocator under contention (fifty times slower per allocation with four threads above); a profile shows time in `malloc` and `free`. Fix: `#[global_allocator]` with mimalloc or jemalloc, measured, or go back to glibc.

**Symptom: HTTPS calls fail only in production with a certificate verification error.** Diagnosis: a `scratch` image with no CA bundle and a client configured to use the system store. Fix: copy the bundle from the build stage, use distroless, or compile roots in with `webpki-roots`, and add the outbound call to the image's smoke test.

**Symptom: memory grows with the number of CPUs on the host, not with load.** Diagnosis: worker threads and glibc arenas sized from a CPU count the platform reports but you do not use. Fix: `TOKIO_WORKER_THREADS` and `MALLOC_ARENA_MAX`, as this repository sets, and log both at start-up.

## What a reviewer flags

- **A runtime image that contains the toolchain** (`FROM rust` in the last stage), or `COPY . .` before the dependency build.
- **`FROM` without a digest**, or an image that runs as root.
- **A native-TLS feature switched on**, directly or through a crate's defaults, which links OpenSSL; check `cargo tree -i openssl-sys`.
- **`opt-level = "z"` in a service's release profile** without a size requirement that justifies the throughput.
- **`panic = "abort"` with no written reason**, or `catch_unwind` in a crate built with it.
- **No SIGTERM handling** in a binary that runs as PID 1.
- **`env!` for a variable a local build will not have**, or `option_env!` without handling the empty string a Docker `ARG` gives.
- **musl without an allocator decision**, and **a C dependency added to a crate that is cross-compiled** without a CI job proving the cross build.

## Try it locally

You need Docker and rustup. Nothing here touches your installed toolchains if you keep the target additions to a throwaway `RUSTUP_HOME`, as this lesson did. Start a new crate with `axum = "0.8"` and `tokio = { version = "1", features = ["rt-multi-thread", "macros", "net", "signal"] }`, and copy the service: its build stamp, `terminated()`, and this `main`:

```rust
#[tokio::main]
async fn main() -> std::io::Result<()> {
    let host: [u8; 4] = if std::env::var_os("IN_CONTAINER").is_some() {
        [0, 0, 0, 0]
    } else {
        [127, 0, 0, 1]
    };
    let port = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47123);
    let listener = TcpListener::bind(SocketAddr::from((host, port))).await?;
    eprintln!(
        "listening on {}, build {BUILD_ID}, {} Tokio workers, available_parallelism = {:?}",
        listener.local_addr()?,
        tokio::runtime::Handle::current().metrics().num_workers(),
        std::thread::available_parallelism().map(usize::from),
    );
    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/version", get(version));
    axum::serve(listener, app)
        .with_graceful_shutdown(terminated())
        .await?;
    eprintln!("drained, exiting");
    Ok(())
}
```

Then, in order:

1. `cargo build --release`, then `file` and `ldd` on `target/release/tiny`. Expect "dynamically linked" and four libraries: `libgcc_s`, `libm`, `libc` and the loader. Sizes depend on your crate versions; this lesson's 1.88 MB used axum 0.8.9 and tokio 1.54.2 on Rust 1.98.1.
2. The size ladder: rebuild with `CARGO_PROFILE_RELEASE_STRIP=true`, then add `CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1`, then `CARGO_PROFILE_RELEASE_OPT_LEVEL=z`, then `CARGO_PROFILE_RELEASE_PANIC=abort`, and `stat -c %s` each binary. Expect roughly -31%, -25%, -18% and -10%.
3. `GIT_COMMIT=$(git rev-parse HEAD) cargo build --release`, run it, and `curl 127.0.0.1:47123/version`: the commit comes back. Build again without the variable: `dev`, and only your crate recompiles.
4. `rustup target add x86_64-unknown-linux-musl` (in your throwaway `RUSTUP_HOME`), build with `--target x86_64-unknown-linux-musl`, and `ldd` it: "statically linked".
5. A multi-stage image: a `rust:1.98-alpine` build stage, then `FROM scratch`, `COPY --from=build`, `USER 65534:65534`, `ENV IN_CONTAINER=1 PORT=8080`. `docker images` should show about 2 MB.
6. `docker run -d --name tiny-test --cpus 2 -p 127.0.0.1:47123:8080 <image>` and `docker logs tiny-test`: 2 workers. Then `time docker stop tiny-test`: well under a second, and `docker inspect -f '{{.State.ExitCode}}' tiny-test` prints 0. Delete the SIGTERM arm of `terminated()`, rebuild, and repeat: about ten seconds, exit 137. `docker rm tiny-test` when done.
7. `cargo install cargo-bloat` and `cargo bloat --release --crates`: `std`, `tokio` and `hyper` at the top.
8. Optional: add the `aarch64-unknown-linux-musl` target and build with `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld`; then add `ring` as a dependency and watch the build script ask for `aarch64-linux-musl-gcc`.

## Exercise

```exercise
id: build-info-without-a-build-id
title: "Fix it: build information that survives a build without one"
prompt: |
  This module stamps the service with its version and commit at compile time, for `/version` and
  the `User-Agent` of outgoing calls. CI passes both as Docker build arguments, so it works there.
  Everywhere else it does not compile: `env!` fails the build when the variable is missing, and this
  exercise is compiled the way a laptop or a plain `docker build` would be, with neither set.

  Make every build compile and describe itself honestly. A missing version is `dev`. A missing
  commit is no commit, shown as `unknown`. A Docker `ARG` that nobody passed arrives as the empty
  string, not as an absent variable, so treat empty exactly like missing. A full commit hash is
  shortened to seven characters, and one shorter than that is shown whole rather than causing a
  panic. `BUILD` is decided at compile time and must stay a `const`.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    //! What this binary is, for the `/version` endpoint and the `User-Agent`
    //! header on outgoing calls. CI builds the release image with
    //! `--build-arg APP_VERSION=1.4.2 --build-arg APP_COMMIT=$GITHUB_SHA`, and the
    //! Dockerfile turns each `ARG` (default `""`) into an `ENV` for `cargo build`.

    pub const SERVICE: &str = "jobqueue";

    #[derive(Debug, PartialEq, Eq)]
    pub struct BuildInfo {
        pub version: &'static str,
        pub commit: Option<&'static str>,
    }

    impl BuildInfo {
        pub const fn from_parts(version: Option<&'static str>, commit: Option<&'static str>) -> Self {
            let version = match version {
                Some(v) => v,
                None => "dev",
            };
            BuildInfo { version, commit }
        }

        /// The first seven characters of the commit, as `git log --oneline` shows it.
        pub fn short_commit(&self) -> &'static str {
            &self.commit.unwrap()[..7]
        }

        /// `jobqueue/1.4.2 (3f9c2ab)`
        pub fn user_agent(&self) -> String {
            format!("{SERVICE}/{} ({})", self.version, self.short_commit())
        }
    }

    /// This binary's build, fixed at compile time.
    pub const BUILD: BuildInfo =
        BuildInfo::from_parts(Some(env!("APP_VERSION")), Some(env!("APP_COMMIT")));
test_file:
  rust: |
    use exercise::*;

    // The build information is decided at compile time: it must stay a `const`.
    const VERSION: &str = BUILD.version;

    #[test]
    fn a_build_without_metadata_is_a_dev_build() {
        // The exercise is compiled with no APP_VERSION or APP_COMMIT set,
        // like `cargo build` on a laptop or a Docker build without --build-arg.
        assert_eq!(VERSION, "dev");
        assert_eq!(BUILD.commit, None, "no APP_COMMIT was set at compile time");
    }

    #[test]
    fn a_dev_build_still_has_a_user_agent() {
        assert_eq!(BUILD.user_agent(), "jobqueue/dev (unknown)");
    }

    #[test]
    fn an_empty_build_argument_counts_as_missing() {
        // An ARG with no --build-arg is the empty string, not an absent variable.
        let info = BuildInfo::from_parts(Some(""), Some(""));
        assert_eq!(info.version, "dev");
        assert_eq!(info.commit, None, "an empty APP_COMMIT is no commit");
        assert_eq!(info.short_commit(), "unknown");
    }

    #[test]
    fn a_full_commit_is_shortened_to_seven_characters() {
        let info = BuildInfo::from_parts(
            Some("1.4.2"),
            Some("3f9c2ab41d07c1e5b0a9e8f7d6c5b4a392817160"),
        );
        assert_eq!(info.user_agent(), "jobqueue/1.4.2 (3f9c2ab)");
    }

    #[test]
    fn a_short_commit_is_kept_whole() {
        let info = BuildInfo::from_parts(Some("1.4.2"), Some("3f9c"));
        assert_eq!(
            info.short_commit(),
            "3f9c",
            "fewer than seven characters is not an error"
        );
    }
hints:
  - "`option_env!(\"APP_COMMIT\")` is an `Option<&'static str>` at compile time: `None` when the variable is not set, where `env!` is a compile error."
  - "A `const fn` can `match` with a guard: `Some(v) if !v.is_empty() => Some(v)`. Run both inputs through one such helper."
  - "`str::get(..7)` returns `None` instead of panicking when the string is shorter; `unwrap_or(commit)` keeps the whole thing."
time_limit_ms: 3000
```

## Senior signals

- You can say what a default Rust binary links dynamically (glibc, libgcc_s) and therefore what its runtime image must contain, and you check it with `ldd` rather than assume.
- You choose glibc plus distroless or musl plus `scratch` by what the process needs at run time (allocator, DNS, certificates, time zones, a user), and you know musl's allocator cost under contention.
- You read release-profile settings as trade-offs with numbers: `strip` and LTO for free size, `"s"`/`"z"` for size at a throughput cost, `panic = "abort"` as a decision about what one panic may take down.
- You ship line numbers without shipping debug info, by splitting it and keeping it per build id.
- You know cross-compilation breaks at the C dependencies, and you pick `cross`, `cargo-zigbuild` or native builders accordingly.
- You make PID 1 handle SIGTERM, size Tokio's workers and glibc's arenas from the service rather than the host, and stamp every binary with the commit it came from.

This is the last lesson of the Rust track. The capstone puts it all together on your own machine: the job-queue service, built in milestones, with axum, sqlx on Postgres and tracing, shipped as the small, stamped, well-behaved binary this lesson describes.

## Check yourself

```quiz
- q: |-
    A teammate adds this to a service. What happens when a developer runs `cargo build` on a laptop where the variable is not set?

    ```rust fails
    const BUILD: &str = env!("JOBQUEUE_GIT_SHA");

    pub fn build_id() -> &'static str {
        BUILD
    }
    ```
  options: ["It builds, and panics on the first call to `build_id()`", "It builds, and `build_id()` returns the empty string", "It builds, and returns the text `JOBQUEUE_GIT_SHA`", "The build fails: the variable is not defined at compile time"]
  answer: 3
  explanation: >-
    env! is expanded by the compiler, and a missing variable is a compile error: "environment variable `JOBQUEUE_GIT_SHA` not defined at compile time". Nothing is deferred to run time, so there is no panic and no empty default. For metadata that only CI provides, use option_env!, which yields None, and decide what an unstamped build reports. The compiler's own help suggests std::env::var, which reads the variable when the program runs, a different thing from what the build was.
- q: |-
    The Dockerfile says `ARG GIT_SHA=""` and `ENV APP_GIT_SHA=${GIT_SHA}`, then runs `cargo build`. Someone builds the image without `--build-arg`. What does this constant hold?

    ```rust
    pub const COMMIT: &str = match option_env!("APP_GIT_SHA") {
        Some(sha) => sha,
        None => "dev",
    };
    ```
  options: ["`\"\"`, because the variable is set to the empty string", "`\"dev\"`, because the build argument was not passed", "The build fails, because `ENV` needs a value", "`\"${GIT_SHA}\"`, because Docker does not expand it"]
  answer: 0
  explanation: >-
    The ARG has a default, the empty string, and ENV sets APP_GIT_SHA to it, so the variable exists while cargo runs and option_env! returns Some(""). /version would report an empty commit. That is why this repository's build_info.rs matches Some(id) if !id.is_empty() before falling back. Docker does expand ${GIT_SHA} in ENV, and an empty ENV value is legal.
- q: >-
    A review of an HTTP API's release profile shows strip = true, lto = "thin", codegen-units = 1 and opt-level = "z". Which setting do you question first?
  options: ["`strip = true`, because it removes the backtraces' function names", "`codegen-units = 1`, because it disables parallel compilation", "`opt-level = \"z\"`, because it trades throughput for kilobytes", "`lto = \"thin\"`, because it makes every link step slower"]
  answer: 2
  explanation: >-
    On a JSON round-trip benchmark opt-level "z" took about twice as long as opt-level 3, to save a few percent of a binary that sits in a multi-megabyte image; for a service that is the wrong trade. strip = true drops symbols and debug info but backtraces can still be symbolicated from a split debug file; thin LTO and one codegen unit cost build time and usually make the code faster and smaller.
- q: >-
    A Rust service built with a plain cargo build --release is copied into a FROM scratch image. The container exits at once with "exec /app: no such file or directory", although `docker export` shows /app is there. What is missing?
  options: ["The executable bit, which `COPY` strips from binaries", "The dynamic loader and glibc, which the binary was linked against", "A shell, which Docker needs to start the entrypoint", "The CA certificates, which Rust's standard library loads at start-up"]
  answer: 1
  explanation: >-
    A default gnu-target binary is dynamically linked: its header names /lib64/ld-linux-x86-64.so.2 as the interpreter, and the kernel's error for a missing interpreter reads as if the program itself were missing. ldd shows the dependencies. Build for musl (statically linked) or use a base image with glibc such as distroless cc. An exec-form ENTRYPOINT needs no shell, and certificates matter only for TLS calls.
- q: >-
    A service on the default multi-threaded Tokio runtime runs in Docker with --cpus 2 on a 32-thread host, with no TOKIO_WORKER_THREADS set. How many worker threads does Tokio start?
  options: ["4, two per CPU to hide blocking work", "2, because the default reads the cgroup CPU quota", "1, because a container counts as a single CPU", "32, one per hardware thread the host has"]
  answer: 1
  explanation: >-
    Tokio's default worker count is std::thread::available_parallelism, which on Linux takes the cgroup CPU quota into account, so --cpus 2 gives 2 workers (measured in this lesson, against 32 with no limit). The trap is a platform that reports a quota far above what you use, which is why this repository sets TOKIO_WORKER_THREADS explicitly. Blocking work goes to a separate pool, not extra workers.
- q: >-
    An axum service is built with panic = "abort". One request triggers an index-out-of-bounds panic in its handler while forty other requests are in flight. What happens to those forty?
  options: ["They complete: Tokio catches the panic at the task boundary", "They fail: the panic aborts the whole process at once", "They complete: hyper turns the panic into a 500 response", "They fail only if they share the panicking connection"]
  answer: 1
  explanation: >-
    Under the abort strategy the panic hook prints and the process aborts: no unwinding, no destructors, and nothing for Tokio's per-task catch to catch. Every in-flight request on the instance fails and the orchestrator must restart it. With the default unwind strategy Tokio would catch the panic in that one task, and the other forty would finish. Choose abort deliberately, for processes that should not outlive a panic.
```
