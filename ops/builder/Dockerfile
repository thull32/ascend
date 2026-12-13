# syntax=docker/dockerfile:1.7
#
# The build service (`ascend-builder`): compiles learners' Rust and Go into
# wasm32-wasip1 test binaries for the grader. Build from the repository root:
#
#   docker build -f ops/builder/Dockerfile -t ascend-builder:local .
#
#   toolchains  Rust 1.98 (+ wasm32-wasip1, clippy) and Go 1.27, both pinned
#   workspace   scripts/builder-toolchains.sh: the blessed crates prebuilt for
#               wasm32-wasip1, Go's caches warm, staticcheck
#   app         the ascend-builder binary (feature `server`)
#   runtime     Debian slim (the toolchains need glibc and zlib), non-root
#
# The service holds no secrets but its token. The prepared workspace is
# root-owned and read-only to the service, except the Go caches and the
# per-job directory, which jobs write to.

# Same image (and digest) the main Dockerfile compiles with, so the Rust
# toolchain is the one the rest of the repository is tested on.
FROM lukemathwalker/cargo-chef:latest-rust-1.98-slim-trixie@sha256:38dfdbf4fda95c516f873f33032e490baa988b75f7d83c7d12f788f770785b36 AS chef
WORKDIR /app

# ---------- toolchains ----------
FROM chef AS toolchains
ARG GO_VERSION=1.27.5
ARG GO_SHA256=174b28eaedab04ef98bf14ee72d24122d14f66fcde618c76028b61d9f88fff91
RUN apt-get update \
 && apt-get install -y --no-install-recommends curl ca-certificates \
 && rm -rf /var/lib/apt/lists/*
RUN rustup target add wasm32-wasip1 && rustup component add clippy
RUN curl -fsSL --retry 3 -o /tmp/go.tar.gz "https://go.dev/dl/go${GO_VERSION}.linux-amd64.tar.gz" \
 && echo "${GO_SHA256}  /tmp/go.tar.gz" | sha256sum -c --quiet \
 && tar -C /usr/local -xzf /tmp/go.tar.gz \
 && rm /tmp/go.tar.gz
ENV PATH=/usr/local/go/bin:$PATH
RUN rm -rf "$(rustc --print sysroot)/share/doc" "$(rustc --print sysroot)/share/man"

# ---------- prepared workspace ----------
FROM toolchains AS workspace
COPY scripts/builder-toolchains.sh /src/scripts/builder-toolchains.sh
COPY crates/builder/toolchain /src/crates/builder/toolchain
RUN bash /src/scripts/builder-toolchains.sh /opt/ascend/builder \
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
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS runtime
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
