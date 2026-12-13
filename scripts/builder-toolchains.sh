#!/usr/bin/env bash
# Prepares the builder's toolchain workspace in DIR from the toolchains on
# PATH (cargo, rustc, clippy-driver with the wasm32-wasip1 target; go), so a
# build job compiles only the learner's code:
#
#   DIR/toolchains.env         where the toolchains are; written last, so a
#                              half-prepared DIR is reported as missing
#   DIR/rust/                  crates/builder/toolchain/rust, built for wasm32-wasip1:
#     cargo-home/ target/      the blessed crates' sources and libraries
#     metadata.json            `cargo metadata` (which crates are blessed)
#     artifacts.jsonl          cargo's artifact messages (exact library paths)
#   DIR/go/template/           crates/builder/toolchain/go (go.mod, go.sum)
#   DIR/go/mod/                GOMODCACHE with the blessed modules
#   DIR/go/cache/              GOCACHE, warm for wasip1/wasm (jobs write to it)
#   DIR/go/staticcheck-cache/  staticcheck's analysis cache (jobs write to it)
#   DIR/bin/staticcheck        pinned, built from source
#
# Fetching needs the network; jobs never do. Idempotent: a second run
# reuses what is there and rebuilds only what changed. Used by
# `make builder`, CI and ops/builder/Dockerfile.
set -euo pipefail
DIR=${1:-runtimes/builder}
STATICCHECK_VERSION=v0.8.2 # staticcheck 2026.2.2
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
TOOLCHAIN="$HERE/crates/builder/toolchain"

fail() {
  echo "builder-toolchains: $*" >&2
  exit 1
}
for tool in cargo rustc clippy-driver go; do
  command -v "$tool" >/dev/null || fail "$tool not found on PATH"
done
SYSROOT=$(rustc --print sysroot)
[ -x "$SYSROOT/bin/clippy-driver" ] || fail "clippy is not installed for $(rustc -V) (rustup component add clippy)"
[ -d "$SYSROOT/lib/rustlib/wasm32-wasip1" ] || fail "the wasm32-wasip1 target is not installed (rustup target add wasm32-wasip1)"
GOROOT=$(go env GOROOT)
[ -x "$GOROOT/bin/go" ] || fail "go env GOROOT ($GOROOT) has no bin/go"

mkdir -p "$DIR"
DIR=$(cd "$DIR" && pwd)
rm -f "$DIR/toolchains.env"
tmp=$(mktemp -d)
trap 'chmod -R u+w "$tmp" 2>/dev/null; rm -rf "$tmp"' EXIT
started=$SECONDS

# ---------- Rust ----------
# The exact compiler jobs use (not a rustup proxy), and none of the caller's
# flags or wrappers: the libraries must match what jobs link against.
mkdir -p "$DIR/rust/src"
cp "$TOOLCHAIN/rust/Cargo.toml" "$TOOLCHAIN/rust/Cargo.lock" "$TOOLCHAIN/rust/clippy.toml" "$DIR/rust/"
cp "$TOOLCHAIN/rust/src/lib.rs" "$DIR/rust/src/lib.rs"
cargo_env=(env -u RUSTFLAGS -u CARGO_ENCODED_RUSTFLAGS -u CARGO_BUILD_RUSTFLAGS -u RUSTC_WRAPPER
  -u RUSTC_WORKSPACE_WRAPPER -u CARGO_BUILD_TARGET -u CARGO_TARGET_DIR
  CARGO_HOME="$DIR/rust/cargo-home" RUSTC="$SYSROOT/bin/rustc" CARGO_TARGET_DIR="$DIR/rust/target")
manifest="$DIR/rust/Cargo.toml"
"${cargo_env[@]}" cargo fetch --locked --manifest-path "$manifest"
"${cargo_env[@]}" cargo metadata --format-version 1 --locked --offline --manifest-path "$manifest" >"$DIR/rust/metadata.json"
# Panic locations in the libraries name their sources; remap the registry
# directory so a test binary reads `tokio-1.54.2/src/...`, not a server path.
# (The grader shows learners what a failing test printed.)
remap=()
for index in "$DIR"/rust/cargo-home/registry/src/*/; do
  remap+=("--remap-path-prefix=${index}=")
done
rustflags=$(IFS=$'\x1f'; echo "${remap[*]}")
"${cargo_env[@]}" CARGO_ENCODED_RUSTFLAGS="$rustflags" cargo build --release --locked --offline \
  --target wasm32-wasip1 --message-format=json --manifest-path "$manifest" >"$DIR/rust/artifacts.jsonl"
# Libraries from earlier runs with other flags or versions are never linked
# (jobs find dependencies by hash) but take space: keep only what this
# build reported.
grep -o '"filenames":\[[^]]*\]' "$DIR/rust/artifacts.jsonl" | grep -o '"/[^"]*"' | tr -d '"' | sort -u >"$tmp/keep"
find "$DIR/rust/target/wasm32-wasip1/release/deps" "$DIR/rust/target/release/deps" -type f \
  \( -name '*.rlib' -o -name '*.rmeta' -o -name '*.so' \) | sort | comm -23 - "$tmp/keep" | xargs -r rm -f
# Registry indexes and downloaded archives are not needed by jobs.
rm -rf "$DIR/rust/cargo-home/registry/cache" "$DIR/rust/cargo-home/registry/index"
echo "builder-toolchains: Rust libraries ready ($((SECONDS - started)) s)"

# ---------- Go ----------
mkdir -p "$DIR/go/template" "$DIR/go/mod" "$DIR/go/cache" "$DIR/go/staticcheck-cache" "$DIR/bin"
cp "$TOOLCHAIN/go/go.mod" "$TOOLCHAIN/go/go.sum" "$TOOLCHAIN/go/template.go" "$TOOLCHAIN/go/template_test.go" \
  "$DIR/go/template/"
mkdir -p "$tmp/home" "$tmp/tmp"
# Exactly the environment of a job (crates/builder/src/go.rs, `ENV`): any
# difference changes the build cache's keys and jobs would rebuild the
# standard library every time.
go_env=(env -i PATH="$GOROOT/bin" HOME="$tmp/home" TMPDIR="$tmp/tmp" GOROOT="$GOROOT"
  GOCACHE="$DIR/go/cache" GOMODCACHE="$DIR/go/mod" STATICCHECK_CACHE="$DIR/go/staticcheck-cache"
  GOOS=wasip1 GOARCH=wasm CGO_ENABLED=0 GOPROXY=off GOSUMDB=off GOFLAGS="-mod=mod -trimpath"
  GOTOOLCHAIN=local GOENV=off GOWORK=off GOTELEMETRY=off)
# Downloads are checked against the template's go.sum.
(cd "$DIR/go/template" && "${go_env[@]}" GOPROXY=https://proxy.golang.org go mod download)
(
  cd "$DIR/go/template"
  # The standard library and the blessed modules, compiled and vetted.
  "${go_env[@]}" go build std
  "${go_env[@]}" go test -c -vet=off -ldflags='-s -w' -o "$tmp/template.wasm" .
  "${go_env[@]}" go vet .
)
echo "builder-toolchains: Go cache warm ($((SECONDS - started)) s)"

# staticcheck for the host, pinned by version and checked against the Go
# checksum database, built with throwaway caches so DIR stays lean.
if [ ! -x "$DIR/bin/staticcheck" ] || ! "$DIR/bin/staticcheck" -version | grep -q "(${STATICCHECK_VERSION#v})"; then
  env -i PATH="$GOROOT/bin" HOME="$tmp/home" GOROOT="$GOROOT" GOCACHE="$tmp/host-cache" GOMODCACHE="$tmp/host-mod" \
    GOBIN="$DIR/bin" GOFLAGS=-trimpath CGO_ENABLED=0 GOTOOLCHAIN=local GOENV=off GOTELEMETRY=off \
    GOPROXY=https://proxy.golang.org GOSUMDB=sum.golang.org \
    go install -ldflags='-s -w' "honnef.co/go/tools/cmd/staticcheck@${STATICCHECK_VERSION}"
fi
(cd "$DIR/go/template" && "${go_env[@]}" "$DIR/bin/staticcheck" -f json -tests=true . >/dev/null)
echo "builder-toolchains: staticcheck ready ($((SECONDS - started)) s)"

{
  echo "# Written by scripts/builder-toolchains.sh; read by ascend-builder."
  echo "PREPARED_AT=$DIR"
  echo "RUST_SYSROOT=$SYSROOT"
  echo "RUST_VERSION=$(rustc -V)"
  echo "GOROOT=$GOROOT"
  echo "GO_VERSION=$(go env GOVERSION)"
  echo "STATICCHECK_VERSION=$("$DIR/bin/staticcheck" -version)"
} >"$DIR/toolchains.env.tmp"
mv "$DIR/toolchains.env.tmp" "$DIR/toolchains.env"
echo "builder-toolchains: $(rustc -V), $(go env GOVERSION) in $DIR ($(du -sh "$DIR" | cut -f1), $((SECONDS - started)) s)"
