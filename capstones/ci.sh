#!/usr/bin/env bash
# Runs everything CI checks for the capstones, exactly as CI runs it.
#
#   DATABASE_URL=postgres://jobq:jobq@127.0.0.1:5440/jobq capstones/ci.sh [go] [rust]
#
# For each language (both by default; a language whose reference directory does not
# exist yet is skipped): lint and unit-test the reference, start it, run conformance
# m2..m5 against it, then check that the starter builds and that its milestone-1 tests
# FAIL (a starter that passes them is a bug). One summary line per step; exits non-zero
# if any step failed. Step logs go to $CAPSTONES_LOG_DIR (default capstones/.ci-logs).
#
# Each language gets a database of its own, named after DATABASE_URL's with _go or _rust
# appended, because each project owns its schema. With psql on PATH they are dropped and
# created afresh; without it they must already exist.
#
# Needs: Go 1.27+, Rust (stable, for rust), Python 3.11+, a Postgres 17 at DATABASE_URL.
# Binds 127.0.0.1:18200 (CAPSTONES_PORT) and the suite's ports 18250-18299.
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LOGS="${CAPSTONES_LOG_DIR:-$HERE/.ci-logs}"
PORT="${CAPSTONES_PORT:-18200}"
: "${DATABASE_URL:?set DATABASE_URL to a Postgres URL, e.g. postgres://jobq:jobq@127.0.0.1:5440/jobq}"
mkdir -p "$LOGS"

failures=0
server_pid=""

# step NAME COMMAND...: runs COMMAND, logging to $LOGS, and prints one summary line.
step() {
	local name="$1"; shift
	local log="$LOGS/${name//[^A-Za-z0-9_.-]/_}.log"
	local start=$SECONDS
	if "$@" >"$log" 2>&1; then
		printf 'PASS  %-40s %4ss\n' "$name" "$((SECONDS - start))"
	else
		printf 'FAIL  %-40s %4ss  (log: %s)\n' "$name" "$((SECONDS - start))" "$log"
		tail -n 30 "$log" | sed 's/^/      /'
		failures=$((failures + 1))
		return 1
	fi
}

# expect_failure COMMAND...: succeeds if COMMAND fails.
expect_failure() {
	if "$@"; then
		echo "expected this to fail, and it passed: $*"
		return 1
	fi
	echo "failed, as it should"
}

# database_for LANG: DATABASE_URL with _LANG appended to the database name, created
# afresh when psql is available.
database_for() {
	local base="${DATABASE_URL%%\?*}" query=""
	[[ "$DATABASE_URL" == *\?* ]] && query="?${DATABASE_URL#*\?}"
	local db="${base##*/}_$1"
	if command -v psql >/dev/null; then
		psql "$DATABASE_URL" -q -v ON_ERROR_STOP=1 \
			-c "DROP DATABASE IF EXISTS \"$db\" WITH (FORCE)" -c "CREATE DATABASE \"$db\"" >&2 || return 1
	fi
	echo "${base%/*}/$db$query"
}

start_server() { # start_server COMMAND DB_URL
	DATABASE_URL="$2" JOBQ_ADDR="127.0.0.1:$PORT" JOBQ_BACKOFF_SCALE_MS=20 $1 >"$LOGS/$LANG_NAME-server.log" 2>&1 &
	server_pid=$!
	for _ in $(seq 100); do
		if python3 -c "import urllib.request,sys; urllib.request.urlopen('http://127.0.0.1:$PORT/healthz', timeout=1)" 2>/dev/null; then
			return 0
		fi
		kill -0 "$server_pid" 2>/dev/null || { echo "the server exited"; cat "$LOGS/$LANG_NAME-server.log"; return 1; }
		sleep 0.2
	done
	echo "the server did not answer /healthz"
	return 1
}

stop_server() {
	[[ -n "$server_pid" ]] || return 0
	kill -TERM "$server_pid" 2>/dev/null
	wait "$server_pid"
	local status=$?
	server_pid=""
	[[ $status -eq 0 ]] || { echo "the server exited $status on SIGTERM"; return 1; }
}
trap 'stop_server >/dev/null 2>&1' EXIT

run_suite() { # run_suite MODULE SERVER_CMD WORKER_CMD DB_URL
	(cd "$HERE/conformance" && JOBQ_URL="http://127.0.0.1:$PORT" JOBQ_BACKOFF_SCALE_MS=20 DATABASE_URL="$4" \
		JOBQ_SERVER_CMD="$2" JOBQ_WORKER_CMD="$3" JOBQ_REQUIRE_ALL=1 python3 -m unittest -v "$1")
}

# conformance LANG SERVER_CMD WORKER_CMD DB_URL: the shared part, the same for every language.
conformance() {
	local lang="$1" server="$2" worker="$3" db="$4"
	LANG_NAME="$lang"
	step "$lang: start the reference" start_server "$server" "$db" || return
	for m in m2_http m3_store m4_worker m5_production; do
		step "$lang: conformance $m" run_suite "$m" "$server" "$worker" "$db"
	done
	step "$lang: stop the reference (exit 0)" stop_server
}

check_go() {
	local ref="$HERE/go/reference" starter="$HERE/go/starter" db
	db="$(database_for go)" || { step "go: create the database" false; return; }
	# go.mod and go.sum as `go mod tidy` leaves them: Go's counterpart of the
	# Rust side's --locked (a build would not notice a stale requirement).
	step "go: reference go.mod tidy" bash -c "cd '$ref' && go mod tidy -diff"
	step "go: reference gofmt" bash -c "cd '$ref' && test -z \"\$(gofmt -l .)\" || { gofmt -l .; false; }"
	step "go: reference vet" bash -c "cd '$ref' && go vet ./..."
	step "go: reference staticcheck" bash -c "cd '$ref' && go tool staticcheck ./..."
	step "go: reference tests (race)" bash -c "cd '$ref' && JOBQ_TEST_DATABASE_URL='$db' go test -race -count=1 ./..."
	step "go: reference build" bash -c "cd '$ref' && go build -o bin/ ./cmd/..." || return
	conformance go "$ref/bin/jobq" "$ref/bin/jobq-worker" "$db"
	step "go: starter go.mod tidy" bash -c "cd '$starter' && go mod tidy -diff"
	step "go: starter gofmt and staticcheck" \
		bash -c "cd '$starter' && test -z \"\$(gofmt -l .)\" && go tool staticcheck ./..."
	step "go: starter builds" bash -c "cd '$starter' && go build ./... && go vet ./..."
	step "go: starter milestone-1 tests fail" expect_failure bash -c "cd '$starter' && go test ./internal/job/"
}

# ---- Rust: capstones/rust (maintained with the Rust reference) ---------------
# The reference's tests read DATABASE_URL: with it, the Postgres store's
# contract tests run too. The starter must compile, pass clippy with its
# allowance, and fail every milestone-1 test (`cargo test --lib`).
rust_starter_tests_fail() { # rust_starter_tests_fail STARTER_DIR
	local out
	if out="$(cd "$1" && cargo test --locked --lib 2>&1)"; then
		echo "$out"
		echo "the starter's milestone-1 tests passed: a starter must leave them failing"
		return 1
	fi
	if ! grep -q "test result: FAILED. 0 passed" <<<"$out"; then
		echo "$out"
		echo "want the milestone-1 tests to compile and every one of them to fail"
		return 1
	fi
	grep "test result" <<<"$out"
}

check_rust() {
	local ref="$HERE/rust/reference" starter="$HERE/rust/starter" db
	db="$(database_for rust)" || { step "rust: create the database" false; return; }
	step "rust: reference fmt" bash -c "cd '$ref' && cargo fmt --check"
	step "rust: reference clippy" bash -c "cd '$ref' && cargo clippy --locked --all-targets -- -D warnings"
	step "rust: reference tests" bash -c "cd '$ref' && DATABASE_URL='$db' cargo test --locked"
	step "rust: reference build" bash -c "cd '$ref' && cargo build --locked --release" || return
	conformance rust "$ref/target/release/jobq" "$ref/target/release/jobq-worker" "$db"
	step "rust: starter fmt and clippy" \
		bash -c "cd '$starter' && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings"
	step "rust: starter builds" bash -c "cd '$starter' && cargo check --locked --all-targets"
	step "rust: starter milestone-1 tests fail" rust_starter_tests_fail "$starter"
}
# ---- end Rust ---------------------------------------------------------------

step "conformance suite compiles" python3 -m py_compile "$HERE"/conformance/*.py
for lang in "${@:-go rust}"; do
	for l in $lang; do
		if [[ ! -d "$HERE/$l/reference" ]]; then
			printf 'SKIP  %-40s\n' "$l: no $l/reference yet"
			continue
		fi
		"check_$l"
	done
done

if ((failures)); then
	echo "$failures step(s) failed"
	exit 1
fi
echo "all steps passed"
