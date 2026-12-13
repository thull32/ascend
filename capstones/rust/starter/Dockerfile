# syntax=docker/dockerfile:1.7
#
# jobq's image: both programs, `jobq` (the default) and `jobq-worker`.
#
#   build    the pinned Rust toolchain compiles both binaries; the registry and
#            target directory are cache mounts, so a rebuild recompiles only
#            what changed (and nothing of them ends up in a layer)
#   runtime  distroless (glibc and CA certificates, no shell, no package
#            manager), running as a non-root user
#
# Both base images are pinned by digest, so a build is reproducible until the
# pin is moved on purpose. Run the worker with
#   docker run --entrypoint /usr/local/bin/jobq-worker ... jobq

# ---------- build ----------
FROM rust:1.98.1-slim-trixie@sha256:4cd829461bd5c4d511c32e269da9cb8929223b666519d8004e35fc8d1d771ab7 AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
 && mkdir /out \
 && cp target/release/jobq target/release/jobq-worker /out/

# ---------- runtime ----------
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:54df941ed0d06a1bd95ef5e0ce391fd8d9f94b64782dc9a60062727849ee3f97
COPY --from=build /out/jobq /out/jobq-worker /usr/local/bin/
# Inside a container the server must listen on every interface to be reached.
ENV JOBQ_ADDR=0.0.0.0:8080
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/usr/local/bin/jobq"]
