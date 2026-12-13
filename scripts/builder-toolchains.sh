#!/usr/bin/env bash
# Prepares the builder's toolchain workspace in DIR, so a build job compiles
# only the learner's code.
#
# Usage: scripts/builder-toolchains.sh [--require-pinned] [DIR]
#
# Toolchains: learners' code is compiled and linted with the versions pinned
# in crates/builder/toolchain/rust-version and go-version (the image installs
# exactly those). Rust is the pinned toolchain when rustup has it installed,
# else whatever rustc is on PATH; Go is the go on PATH. A version other than
# the pinned one gets a warning (lints and errors may differ from production),
# or is an error with --require-pinned or BUILDER_REQUIRED=1 (CI, the image).
# Rust needs clippy and the wasm32-wasip1 target.
#
#
#   DIR/toolchains.env         where the toolchains are; written last, so a
#                              half-prepared DIR is reported as missing
#   DIR/rust/                  crates/builder/toolchain/rust, built for wasm32-wasip1:
#     cargo-home/ target/      the blessed crates' sources and libraries
#     metadata.json            `cargo metadata` (which crates are blessed)
#     artifacts.jsonl          cargo's artifact messages: the only record of
#                              where the libraries are (see "Rust" below)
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
REQUIRE_PINNED=
[ "${BUILDER_REQUIRED:-}" = 1 ] && REQUIRE_PINNED=1
if [ "${1:-}" = --require-pinned ]; then
  REQUIRE_PINNED=1
  shift
fi
DIR=${1:-runtimes/builder}
STATICCHECK_VERSION=v0.8.2 # staticcheck 2026.2.2
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
TOOLCHAIN="$HERE/crates/builder/toolchain"
PINNED_RUST=$(tr -d '[:space:]' <"$TOOLCHAIN/rust-version")
PINNED_GO=$(tr -d '[:space:]' <"$TOOLCHAIN/go-version")

fail() {
  echo "builder-toolchains: $*" >&2
  exit 1
}
# The pinned Rust if rustup has it (never installing it), else PATH's.
if command -v rustup >/dev/null && pinned=$(RUSTUP_AUTO_INSTALL=0 rustup which --toolchain "$PINNED_RUST" rustc 2>/dev/null); then
  SYSROOT=$("$pinned" --print sysroot)
else
  command -v rustc >/dev/null || fail "rustc not found on PATH, and rustup has no $PINNED_RUST toolchain"
  SYSROOT=$(rustc --print sysroot)
fi
RUSTC="$SYSROOT/bin/rustc"
CARGO="$SYSROOT/bin/cargo"
[ -x "$CARGO" ] || CARGO=$(command -v cargo) || fail "cargo not found for $("$RUSTC" -V)"
[ -x "$SYSROOT/bin/clippy-driver" ] || fail "clippy is not installed for $("$RUSTC" -V) (rustup component add clippy)"
[ -d "$SYSROOT/lib/rustlib/wasm32-wasip1" ] || fail "the wasm32-wasip1 target is not installed for $("$RUSTC" -V) (rustup target add wasm32-wasip1)"
command -v go >/dev/null || fail "go not found on PATH"
GOROOT=$(go env GOROOT)
[ -x "$GOROOT/bin/go" ] || fail "go env GOROOT ($GOROOT) has no bin/go"
rust_version=$("$RUSTC" -V | cut -d' ' -f2)
# What jobs run is GOROOT's go (a GOROOT in the environment can point away
# from the go on PATH), so that is the version that counts.
go_version=$("$GOROOT/bin/go" env GOVERSION)
differ=()
[ "$rust_version" = "$PINNED_RUST" ] || differ+=("rustc $rust_version is not the pinned $PINNED_RUST (rustup toolchain install $PINNED_RUST --profile minimal -c clippy -t wasm32-wasip1)")
[ "$go_version" = "go$PINNED_GO" ] || differ+=("$go_version is not the pinned go$PINNED_GO (put it first on PATH)")
if [ ${#differ[@]} -gt 0 ]; then
  message="$(IFS=';'; echo "${differ[*]}" | sed 's/;/; /g'). Production compiles learners' code with the versions in crates/builder/toolchain/rust-version and go-version, so lints and errors here may differ"
  [ -z "$REQUIRE_PINNED" ] || fail "$message."
  echo "builder-toolchains: warning: $message (--require-pinned makes this an error)." >&2
fi

mkdir -p "$DIR"
DIR=$(cd "$DIR" && pwd)
rm -f "$DIR/toolchains.env"
tmp=$(mktemp -d)
trap 'chmod -R u+w "$tmp" 2>/dev/null; rm -rf "$tmp"' EXIT
started=$SECONDS

# ---------- Rust ----------
# The exact compiler jobs use (not a rustup proxy), and none of the caller's
# flags or wrappers: the libraries must match what jobs link against.
# RUSTUP_TOOLCHAIN is dropped too: cargo would pass it to anything it runs.
mkdir -p "$DIR/rust/src"
cp "$TOOLCHAIN/rust/Cargo.toml" "$TOOLCHAIN/rust/Cargo.lock" "$TOOLCHAIN/rust/clippy.toml" "$DIR/rust/"
cp "$TOOLCHAIN/rust/src/lib.rs" "$DIR/rust/src/lib.rs"
cargo_env=(env -u RUSTFLAGS -u CARGO_ENCODED_RUSTFLAGS -u CARGO_BUILD_RUSTFLAGS -u RUSTC_WRAPPER
  -u RUSTC_WORKSPACE_WRAPPER -u CARGO_BUILD_TARGET -u CARGO_TARGET_DIR -u CARGO_BUILD_BUILD_DIR -u RUSTUP_TOOLCHAIN
  PATH="$SYSROOT/bin:$PATH" CARGO_HOME="$DIR/rust/cargo-home" RUSTC="$RUSTC" CARGO_TARGET_DIR="$DIR/rust/target")
manifest="$DIR/rust/Cargo.toml"
"${cargo_env[@]}" "$CARGO" fetch --locked --manifest-path "$manifest"
"${cargo_env[@]}" "$CARGO" metadata --format-version 1 --locked --offline --manifest-path "$manifest" >"$DIR/rust/metadata.json"
# Panic locations in the libraries name their sources; remap the registry
# directory so a test binary reads `tokio-1.54.2/src/...`, not a server path.
# (The grader shows learners what a failing test printed.)
remap=()
for index in "$DIR"/rust/cargo-home/registry/src/*/; do
  remap+=("--remap-path-prefix=${index}=")
done
rustflags=$(IFS=$'\x1f'; echo "${remap[*]}")
# Where cargo puts the libraries is not an interface. Cargo 1.100.0
# (rust-lang/cargo#17354, "Cargo now uses a new directory layout for
# intermediate build artifacts"; the layout "is not a stable interface and is
# subject to change") moved them from target/<triple>/release/deps/ to a
# directory per build unit, target/<triple>/release/build/<package>/<hash>/out/,
# and tells tools to "use Cargo's JSON messages to locate build artifacts".
# Cargo 1.99 changed nothing here. So every library path, here and in the
# builder (--extern and the -L dependency= directories,
# crates/builder/src/workspace.rs), is read from the artifact messages
# (artifacts.jsonl), and no directory under target/ is assumed.
#
# A target directory another compiler built is discarded whole: nothing it
# holds is reused, and its layout may be another one.
built_by=$("$RUSTC" -V)
if [ -d "$DIR/rust/target" ] && [ "$(cat "$DIR/rust/target/.built-by" 2>/dev/null)" != "$built_by" ]; then
  rm -rf "$DIR/rust/target"
fi
if [ -f "$DIR/rust/artifacts.jsonl" ]; then
  mv "$DIR/rust/artifacts.jsonl" "$tmp/previous.jsonl"
fi
"${cargo_env[@]}" CARGO_ENCODED_RUSTFLAGS="$rustflags" cargo build --release --locked --offline \
  --target wasm32-wasip1 --message-format=json --manifest-path "$manifest" >"$tmp/artifacts.jsonl"
mkdir -p "$DIR/rust/target"
echo "$built_by" >"$DIR/rust/target/.built-by"
# Every file cargo reported, one per line.
filenames() {
  grep -o '"filenames":\[[^]]*\]' "$1" | grep -o '"/[^"]*"' | tr -d '"' | sort -u
}
# Libraries from an earlier run with other flags or a changed lockfile are
# never linked (jobs name each blessed crate's file, and rustc picks the rest
# by hash) but take space: remove what the previous run reported and this
# one did not, and the directories that leaves empty.
if [ -f "$tmp/previous.jsonl" ]; then
  comm -23 <(filenames "$tmp/previous.jsonl") <(filenames "$tmp/artifacts.jsonl") | xargs -r rm -f
  find "$DIR/rust/target" -mindepth 1 -type d -empty -delete
fi
# Every reported file exists, or the workspace is not what jobs expect.
missing=$(filenames "$tmp/artifacts.jsonl" | while read -r f; do [ -e "$f" ] || echo "$f"; done)
[ -z "$missing" ] || fail "cargo reported files that do not exist: $missing"
mv "$tmp/artifacts.jsonl" "$DIR/rust/artifacts.jsonl"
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
  echo "RUST_VERSION=$("$RUSTC" -V)"
  echo "GOROOT=$GOROOT"
  echo "GO_VERSION=$go_version"
  echo "STATICCHECK_VERSION=$("$DIR/bin/staticcheck" -version)"
} >"$DIR/toolchains.env.tmp"
mv "$DIR/toolchains.env.tmp" "$DIR/toolchains.env"
echo "builder-toolchains: $("$RUSTC" -V), $go_version in $DIR ($(du -sh "$DIR" | cut -f1), $((SECONDS - started)) s)"
