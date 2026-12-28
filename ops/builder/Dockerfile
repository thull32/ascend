# syntax=docker/dockerfile:1.7
#
# The build service (`ascend-builder`): compiles learners' Rust and Go into
# wasm32-wasip1 test binaries for the grader. Build from the repository root:
#
#   docker build -f ops/builder/Dockerfile -t ascend-builder:local .
#
#   toolchains  the Rust (+ wasm32-wasip1, clippy) and Go that learners' code is
#               compiled with: exactly crates/builder/toolchain/rust-version
#               and go-version (go-version.sha256), which CI also tests with
#   workspace   scripts/builder-toolchains.sh: the blessed crates prebuilt for
#               wasm32-wasip1, Go's caches warm, staticcheck
#   app         the ascend-builder binary (feature `server`)
#   runtime     Debian slim (the toolchains need glibc and zlib), non-root
#
# The service holds no secrets but its token. The prepared workspace is
# root-owned and read-only to the service, except the Go caches and the
# per-job directory, which jobs write to.

# Same image (and digest) the main Dockerfile compiles with; the app is built
# with its Rust. Learners' code is compiled with the pinned Rust installed in
# the toolchains stage, which is the same version unless the pin moves on.
FROM lukemathwalker/cargo-chef:latest-rust-1.100-slim-trixie@sha256:155d5eaab858c31da5cb7eb8fcd7f14c9efd084c60f47b46708eb0a13a5b75fe AS chef
WORKDIR /app

# ---------- toolchains ----------
FROM chef AS toolchains
RUN apt-get update \
 && apt-get install -y --no-install-recommends curl ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY crates/builder/toolchain/rust-version crates/builder/toolchain/go-version \
     crates/builder/toolchain/go-version.sha256 /pinned/
# Exactly the pinned Rust, as the only toolchain (the runtime copies them
# all), and the image fails to build if rustc says otherwise.
RUN set -eu; \
    rust=$(cat /pinned/rust-version); \
    rustup toolchain install "$rust" --profile minimal -c clippy -t wasm32-wasip1; \
    rustup default "$rust"; \
    for t in $(rustup toolchain list | cut -d' ' -f1); do \
      case "$t" in "$rust"-*) ;; *) rustup toolchain uninstall "$t" ;; esac; \
    done; \
    if [ "$(rustc -V | cut -d' ' -f2)" != "$rust" ]; then \
      echo "rustc -V is '$(rustc -V)', not the pinned $rust" >&2; exit 1; \
    fi
# The pinned Go, checked against go-version.sha256 (which names the
# tarball, so moving go-version without it fails here).
RUN set -eu; \
    go=$(cat /pinned/go-version); \
    cd /tmp; \
    curl -fsSL --retry 3 -o "go${go}.linux-amd64.tar.gz" "https://go.dev/dl/go${go}.linux-amd64.tar.gz"; \
    sha256sum -c --strict /pinned/go-version.sha256; \
    tar -C /usr/local -xzf "go${go}.linux-amd64.tar.gz"; \
    rm "go${go}.linux-amd64.tar.gz"; \
    if [ "$(/usr/local/go/bin/go env GOVERSION)" != "go$go" ]; then \
      echo "go is '$(/usr/local/go/bin/go env GOVERSION)', not the pinned go$go" >&2; exit 1; \
    fi
ENV PATH=/usr/local/go/bin:$PATH
RUN rm -rf "$(rustc --print sysroot)/share/doc" "$(rustc --print sysroot)/share/man"

# ---------- prepared workspace ----------
FROM toolchains AS workspace
COPY scripts/builder-toolchains.sh /src/scripts/builder-toolchains.sh
COPY crates/builder/toolchain /src/crates/builder/toolchain
RUN bash /src/scripts/builder-toolchains.sh --require-pinned /opt/ascend/builder \
 # What jobs write to moves aside, to be copied in owned by the service user.
 && mkdir -p /writable \
 && mv /opt/ascend/builder/go/cache /writable/go-cache \
 && mv /opt/ascend/builder/go/staticcheck-cache /writable/staticcheck-cache \
 && rm -rf /opt/ascend/builder/jobs && mkdir /writable/jobs

# ---------- app ----------
FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migration migration
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS app
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --recipe-path recipe.json -p ascend-builder --features server
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migration migration
RUN cargo build --release -p ascend-builder --features server \
 && cp target/release/ascend-builder /ascend-builder

# ---------- runtime ----------
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS runtime
RUN useradd --system --uid 10001 --home-dir /nonexistent --shell /usr/sbin/nologin builder
# The toolchains at the paths the workspace recorded (RUST_SYSROOT, GOROOT).
COPY --from=toolchains /usr/local/rustup/toolchains /usr/local/rustup/toolchains
COPY --from=toolchains /usr/local/go /usr/local/go
COPY --from=workspace /opt/ascend/builder /opt/ascend/builder
COPY --from=workspace --chown=builder:builder /writable/go-cache /opt/ascend/builder/go/cache
COPY --from=workspace --chown=builder:builder /writable/staticcheck-cache /opt/ascend/builder/go/staticcheck-cache
COPY --from=workspace --chown=builder:builder /writable/jobs /opt/ascend/builder/jobs
COPY --from=app /ascend-builder /usr/local/bin/ascend-builder
ENV BUILDER_DIR=/opt/ascend/builder \
    HOST=0.0.0.0 \
    PORT=8080 \
    RUST_LOG=info,ascend_builder=info
EXPOSE 8080
USER builder
ENTRYPOINT ["/usr/local/bin/ascend-builder"]
