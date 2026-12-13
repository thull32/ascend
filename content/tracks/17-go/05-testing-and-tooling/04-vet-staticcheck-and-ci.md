---
slug: vet-staticcheck-and-ci
title: "Vet, staticcheck and CI: the standard a machine holds for you"
description: "How Go code is held to a standard without a human in the loop, run on real code: gofmt and goimports, go fix's modernisers, go vet and the subset go test runs, staticcheck's checks, configuration and suppressions, golangci-lint with a small configuration and its hidden defaults, govulncheck's call-level reports, module hygiene, and a CI recipe you can copy."
minutes: 50
difficulty: medium
tags: [go, golang, gofmt, goimports, go-vet, staticcheck, golangci-lint, govulncheck, go-mod, ci, github-actions, linting]
---
A Python project assembles its quality gate from parts. `black` formats, `ruff` lints, `mypy` type-checks, `pip-audit` scans dependencies; each is a separate install with its own section in `pyproject.toml`, and each team decides which to adopt and how strictly. The habit that comes to Go with it is to treat everything beyond "it compiles and the tests pass" as optional polish, added later if someone sets it up. Here is a stock service's first Go package, in that spirit:

```go
// Report logs the stock level of one SKU.
func (s Stock) Report(sku string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	log.Printf("%s: %d units left", s.units[sku])
}

// Reserve takes n units of sku, giving up after a second.
func (s *Stock) Reserve(ctx context.Context, sku string, n int, store func(context.Context) error) error {
	ctx, _ = context.WithTimeout(ctx, time.Second)
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.units[sku] < n {
		return fmt.Errorf("reserve %d of %s: only %d left", n, sku, s.units[sku])
	}
	s.units[sku] -= n
	return store(ctx)
}
```

It compiles. `go test` refuses it anyway:

```text
$ go test .
# example.com/inventory
# [example.com/inventory]
./inventory.go:23:14: log.Printf format %s has arg s.units[sku] of wrong type int
FAIL	example.com/inventory [build failed]
```

The author fixes the format string, the tests pass, and the pull request goes up. Then the reviewer runs one more command:

```text
$ go vet .
inventory.go:20:9: Report passes lock by value: example.com/inventory.Stock contains sync.Mutex
inventory.go:28:7: the cancel function returned by context.WithTimeout should be called, not discarded, to avoid a context leak
```

Both are real bugs. `Report` has a value receiver, so it locks a copy of the mutex that no other goroutine holds, and reads the map while `Reserve` writes it. `Reserve` throws away the function that releases the timeout's timer and context. Neither shows up in a test. In Go these checks are not a toolbox you assemble: the formatter and the vetter ship with the compiler, `go test` already runs part of vet, and the community treats their output as part of what "compiles" means. This lesson covers that standard and the tools around it, run on real code with Go 1.27.5, staticcheck 2026.2.2, golangci-lint 2.16.0 and govulncheck 1.11.0, on a 32-thread Ryzen 9 9950X3D under WSL2. It is also the standard you have been held to in every exercise of this track: the grader runs `go vet` and staticcheck on your file, and a finding fails it.

## `gofmt`: no one's favourite, everyone's favourite

[Go Proverbs](https://go-proverbs.github.io/) puts the whole argument in one line: "Gofmt's style is no one's favorite, yet gofmt is everyone's favorite." [Effective Go](https://go.dev/doc/effective_go)'s "Formatting" section explains it: formatting issues are "the most contentious but the least consequential", so Go lets the machine decide them, and if `gofmt`'s answer looks wrong, "rearrange your program (or file a bug about `gofmt`), don't work around it." There are no options to argue about. `gofmt` decides indentation (tabs), spacing around operators, the alignment of struct fields and comments, brace placement, and the order of imports within a block. It does not decide line length (Effective Go: "Go has no line length limit"), names, or how you split a function. Go code reviews almost never contain a comment about formatting, and that time goes to something else.

Two companions finish the job. `gofmt -s` also simplifies: `[]Point{Point{0, 0}}` becomes `[]Point{{0, 0}}` and `a[0:len(a)]` becomes `a[0:]`. `goimports` (from `golang.org/x/tools`) formats as `gofmt` does and also manages imports: it removes unused ones, adds missing ones, and splits them into groups. On a file importing `os` (unused), `go-cmp`, and a package of its own module, and using `strings` without importing it:

```text
$ goimports -local example.com/shop -d shop.go
(diff headers cut)
 import (
-	"os"
+	"strings"
+
 	"github.com/google/go-cmp/cmp"
+
 	"example.com/shop/internal/price"
 )
```

Standard library, then third-party, then (with `-local`) your own module: the grouping most Go codebases use. `gofmt` alone only sorted the three original imports alphabetically within one block. Editors run `goimports` (or gopls, which does the same) on save, so in practice nobody runs either by hand; CI checks that nobody forgot. One version note belongs in your CI design: Go 1.27 changed `gofmt`'s alignment logic so that it no longer varies across CPU architectures, and its release notes warn that it "may produce minor whitespace changes" in already formatted code. A format check must run the same Go version as the developers, which is one more reason to pin it.

## `go fix`: the modernisers

Go 1.26 rebuilt `go fix` on the same analysis framework as `go vet`, as the home of the *modernisers*: analyzers that rewrite code to newer idioms and APIs without changing what it does. `go tool fix help` on 1.27 lists 26 analyzers, among them `rangeint` (three-clause loops to `for i := range n`), `minmax`, `slicescontains`, `stringscut`, `waitgroupgo` (renamed from `waitgroup` in 1.27), and `errorsastype`. Run on the opening `Render` from the [fuzzing, benchmarks and profiling lesson](/learn/go/testing-and-tooling/fuzzing-benchmarks-and-profiling) and an `errors.As` call:

```text
$ go fix -diff .
(file headers and the import hunk cut)
@@ -18,17 +19,16 @@
 
 // Render returns samples as `name{labels} value` lines.
 func Render(samples []Sample) string {
-	out := ""
+	var out strings.Builder
 	for _, s := range samples {
-		out += s.Name + "{" + s.Labels + "} " + strconv.FormatFloat(s.Value, 'g', -1, 64) + "\n"
+		out.WriteString(s.Name + "{" + s.Labels + "} " + strconv.FormatFloat(s.Value, 'g', -1, 64) + "\n")
 	}
-	return out
+	return out.String()
 }
 
 // MissingPath returns the path of a missing file, if err says so.
 func MissingPath(err error) (string, bool) {
-	var pe *fs.PathError
-	if errors.As(err, &pe) {
+	if pe, ok := errors.AsType[*fs.PathError](err); ok {
 		return pe.Path, true
 	}
 	return "", false
```

The first rewrite is the first of that lesson's two optimisation steps, mechanically: it removes the quadratic copying and keeps one allocation per line. The second uses `errors.AsType`, new in Go 1.26. `-diff` exits non-zero when there is something to change, so it can gate CI; this course does not recommend that. Run `go fix` once when you raise the `go` line in `go.mod`, review its diff like any other change, and commit it on its own.

## `go vet`: the analyzers the toolchain trusts

`go vet` runs a suite of analyzers over type-checked code, and the suite is curated for a low false-positive rate: an analyzer joins only when its reports are nearly always bugs. Go 1.27's vet runs 35 by default. The ones that catch real bugs in services:

| Analyzer | Finds |
|---|---|
| `printf` | Format strings whose verbs and arguments disagree; since 1.24, `Printf(s)` with a non-constant `s`; since 1.27, `%w` wrapping a `*E` whose `E` implements `error` |
| `copylocks` | A value containing a `sync.Mutex`, `WaitGroup` or similar passed or received by value |
| `lostcancel` | A `CancelFunc` from `context.WithCancel`/`WithTimeout` that is discarded or not called on every path |
| `loopclosure` | A loop variable captured by a goroutine or deferred closure, in modules before Go 1.22 |
| `unusedresult` | A discarded result of a pure function such as `fmt.Sprintf` or `errors.New` |
| `structtag` | Malformed struct tags, and two fields with the same JSON or XML name |
| `atomic` | `x = atomic.AddInt64(&x, 1)`, which races |
| `waitgroup` | `wg.Add(1)` inside the goroutine it counts (1.25) |
| `httpresponse` | Using an HTTP response before checking the error |
| `tests` | Malformed test, fuzz, benchmark and example names and signatures, which silently do not run (1.24) |
| `stdversion` | A standard-library symbol newer than the module's `go` line |

`loopclosure` shows how the language and the tools move together. Before Go 1.22 a `for` loop had one variable for all iterations, and closures that captured it saw whatever value it held when they ran: a bug common enough that the language changed to remove it. 1.22 gave each iteration its own variable, for modules that declare `go 1.22` or later, and vet followed. The same file, with only the `go` line changed:

```text
$ go vet .        # go.mod says go 1.21
loop.go:18:13: loop variable v captured by func literal
$ go vet .        # go.mod says go 1.27
$
```

Two analyzers people expect are not in `go vet`. `nilness` (a nil pointer dereferenced on a path where it is provably nil) and `shadow` (a variable declared over one from an outer scope) live in `golang.org/x/tools`. gopls runs `nilness` in your editor by default and `shadow` only if you enable it, because shadowing is often deliberate (`err` in an inner scope).

### The subset `go test` runs

`go help test` lists what `go test` vets before it runs anything: `atomic`, `bools`, `buildtag`, `directive`, `errorsas`, `ifaceassert`, `nilfunc`, `printf`, `stdversion`, `stringintconv` and `tests`, "a high-confidence subset". A finding fails the build, which is why the opening's format string never reached a test. `stdversion` joined in 1.27. `copylocks` and `lostcancel` are not in the subset, and the opening's tests passed with both bugs in place: green tests are not a vet run. vet also has no suppression comment. If an analyzer is wrong about a line, change the line.

## staticcheck: correctness, simplicity, style

[Staticcheck](https://staticcheck.dev/docs/checks) is the de facto second linter: one maintainer's suite of about 150 checks (2026.2.2 lists 149), with a reputation, like vet's, for findings worth reading. Its checks page groups them four ways:

- **SA** ("staticcheck"): correctness. Misuse of the standard library, concurrency bugs, code that does nothing (SA4006: a value assigned and never read, "Forgotten error check or dead code?"), impossible comparisons (SA4023, the nil-interface trap).
- **S** ("simple"): simplifications. S1008 replaces `if cond { return true }; return false` with `return cond`.
- **ST** ("stylecheck"): style, several rules straight from Go Code Review Comments ("Error Strings", "Initialisms"). ST1005: error strings are not capitalised and do not end with punctuation. ST1003: `userId` should be `userID`.
- **QF** ("quickfix"): refactorings that gopls offers in the editor.

Every check is on by default except eight: `SA9003` and seven ST checks (ST1000, ST1003, ST1016 and ST1020 to ST1023: package comments, identifier names, receiver names, and the form of doc comments). The documentation's default configuration lists exactly those as removed. They are the checks where a reasonable codebase disagrees, or where turning them on in old code produces hundreds of findings at once; adopt them deliberately, one at a time. Configuration is a `staticcheck.conf` in TOML, which applies to its directory and below:

```text
checks = ["inherit", "ST1003", "ST1016"]
initialisms = ["inherit", "SKU"]
```

`inherit` keeps the defaults and adds to them. This platform's exercises work the same way: the grader runs staticcheck with its defaults and adds the checks an exercise lists in `lints`.

### Suppressions, and when one is acceptable

```go fragment
//lint:ignore SA1019 the vendor SDK still requires the deprecated field; remove when it does not
```

`//lint:ignore` takes check IDs and a reason, and the reason is required. It applies to the next line; `//lint:file-ignore` applies to a file. A suppression is acceptable when the finding is correct about the code and wrong about the situation: a deprecated API you must keep until a dependency moves, generated code, a test that deliberately does the forbidden thing. It is not acceptable when the honest reason would be "I disagree with the check here" about a correctness check; those are the suppressions that hide bugs, and the second exercise is one. Staticcheck guards against rot: a line-level directive that no longer matches a finding is itself reported, "this linter directive didn't match anything; should it be removed?". When the code changes, the suppression cannot outlive its reason unnoticed.

## golangci-lint: a runner for many linters

golangci-lint runs dozens of linters (2.16.0 lists more than a hundred) in one process over one type-checked build, with one configuration file and one output format. It includes vet's analyzers and staticcheck's checks, and adds the third-party linters that the first two do not have. The case for it, measured: this function is clean under `go vet` and staticcheck, and has three bugs:

```go
// Fetch downloads url and returns its first line.
func Fetch(url string) (string, error) {
	resp, err := http.Get(url)
	if err != nil {
		return "", err
	}
	line, err := bufio.NewReader(resp.Body).ReadString('\n')
	if err == io.EOF {
		return line, nil
	}
	return line, err
}

// Save writes the feed to path.
func Save(path, data string) error {
	f, err := os.Create(path)
	if err != nil {
		return err
	}
	f.WriteString(data)
	return f.Close()
}
```

```text
$ go vet ./... && staticcheck ./...
$ golangci-lint run ./...
feed.go:14:23: response body must be closed (bodyclose)
feed.go:31:15: Error return value of `f.WriteString` is not checked (errcheck)
feed.go:19:5: comparing with == will fail on wrapped errors. Use errors.Is to check for a specific error (errorlint)
3 issues:
(per-linter counts and source excerpts cut)
```

A response body that is never closed leaks the connection; a failed write is reported as success; an `io.EOF` wrapped by a reader is treated as a failure. Here is a configuration that finds those and little else:

```yaml
version: "2"

linters:
  default: standard # errcheck, govet, ineffassign, staticcheck, unused
  enable:
    - bodyclose     # an http.Response body that is never closed
    - errorlint     # == and type assertions on errors that may be wrapped
    - nolintlint    # every //nolint names the linter and says why
    - sqlclosecheck # sql.Rows and sql.Stmt that are never closed
  settings:
    nolintlint:
      require-explanation: true
      require-specific: true

formatters:
  enable:
    - gofmt
    - goimports

issues:
  max-issues-per-linter: 0 # report everything: the default stops at 50 per linter,
  max-same-issues: 0       # at 3 with the same text,
  uniq-by-line: false      # and at one per line
```

How each candidate earns its place, from its own description and from running it:

| Linter | What it checks | Verdict |
|---|---|---|
| `errcheck`, `govet`, `ineffassign`, `staticcheck`, `unused` | The `standard` set: unchecked errors, vet, dead assignments, staticcheck, unused code | Keep: high signal, low noise |
| `bodyclose`, `sqlclosecheck` | Response bodies, `sql.Rows` and statements never closed | Keep in services: each finding is a leak |
| `errorlint` | `==` and type assertions on errors since Go 1.13's wrapping | Keep: each finding is a latent bug |
| `nolintlint` | `//nolint` without a linter name or a reason | Keep: it is the suppression discipline |
| `exhaustive` | A `switch` on an enum type that misses a value | Adopt where you model enums with `iota` and want the compiler-like check |
| `gocritic` | Bugs, performance and style, in many small checks | Opt in to specific checks, not the default set |
| `revive` | A configurable successor to `golint`: naming, comments, style | Overlaps staticcheck's ST checks; pick one |
| `gosec` | Security heuristics | Run separately and triage; on the two example files its four findings were two false positives (G107 on a URL parameter, G304 on a file path parameter) and two duplicates of `errcheck` and `lostcancel` |

The honest downsides are three. **Hidden output**: golangci-lint by default shows one finding per line (`uniq-by-line`) and stops at 3 of the same message and 50 per linter. With `gosec`, `revive`, `gocritic` and `exhaustive` added, on the two example files, it reported 7 issues; with `--uniq-by-line=false`, 10: `bodyclose` and `lostcancel` had been hidden behind `gosec` findings on the same lines, and one `gosec` finding behind `errcheck`. **Lag**: each release is built against a Go version, and a new Go release can break it until golangci-lint catches up, so pin its version and upgrade it with Go. **Bikeshedding**: a configuration with forty linters invites arguments that `gofmt` ended. "Enable everything" produces thousands of findings on day one and a team that learns to ignore the linter.

The suppression discipline is the same as staticcheck's: `//nolint:errcheck // the error is reported by Close below`, with `nolintlint` refusing a bare `//nolint`. A bare `//nolint` silences every linter on the line, including the one that would have found the next bug there.

## `govulncheck`: only what you call

A dependency scanner (Dependabot alerts, `pip-audit`, `npm audit`) reports every known vulnerability in every module version you depend on. Most of those are in code you never call. `govulncheck` reads your module's call graph and reports a vulnerability only when your code can reach the vulnerable function; the Go blog's ["Vulnerability Management for Go"](https://go.dev/blog/vuln) (Julie Qiu, 2022) describes it as reducing noise "by only surfacing vulnerabilities in functions that your code is actually calling". Two commands, both depending on `golang.org/x/text` v0.3.7. The first calls `language.ParseAcceptLanguage`:

```text
$ govulncheck ./...
=== Symbol Results ===

Vulnerability #1: GO-2022-1059
    Denial of service via crafted Accept-Language header in
    golang.org/x/text/language
  More info: https://pkg.go.dev/vuln/GO-2022-1059
  Module: golang.org/x/text
    Found in: golang.org/x/text@v0.3.7
    Fixed in: golang.org/x/text@v0.3.8
    Example traces found:
      #1: main.go:12:46: langpref.main calls language.ParseAcceptLanguage

Your code is affected by 1 vulnerability from 1 module.
This scan also found 0 vulnerabilities in packages you import and 2
vulnerabilities in modules you require, but your code doesn't appear to call
these vulnerabilities.
```

The second imports the same package but calls only `language.Make`:

```text
$ govulncheck ./...
=== Symbol Results ===

No vulnerabilities found.

Your code is affected by 0 vulnerabilities.
This scan also found 1 vulnerability in packages you import and 2
vulnerabilities in modules you require, but your code doesn't appear to call
these vulnerabilities.
```

The first exits with status 3, the second with 0, so CI fails only on the reachable one. The scan took 1.3 seconds. With a finding, the order of work is: upgrade to the "Fixed in" version (`go get golang.org/x/text@v0.3.8` cleared it here), run the tests, ship. If there is no fixed version, the trace says which of your call sites reaches the vulnerable function, which is where a mitigation goes (validate or bound the input before the call). Do not suppress it; govulncheck has no ignore list by design, so an unfixable finding is a decision to record and revisit. `-mode=binary` scans a built binary, which covers a deployed artifact whose source you no longer have checked out.

## Module hygiene

`go.mod` and `go.sum` are code, and they drift. `go mod tidy` adds what imports need and removes what they no longer use; `go mod tidy -diff` (Go 1.23) prints what it would change and exits non-zero if anything would, which makes it a CI check. Right after a `go get` upgrade in the example above:

```text
$ go mod tidy -diff
diff current/go.mod tidy/go.mod
-require golang.org/x/text v0.3.8 // indirect
+require golang.org/x/text v0.3.8
diff current/go.sum tidy/go.sum
-golang.org/x/text v0.3.7 h1:olpwvP2KacW1ZWvsR7uQhoyTYvKAupfQrRGBFM352Gk=
-golang.org/x/text v0.3.7/go.mod h1:u+2+/6zg+i71rQMx5EYifcz6MCKuco9NR6JIITiCfzQ=
(diff headers and unchanged lines cut)
```

A dependency marked `// indirect` that is direct, and checksums for a version no longer used: harmless, and exactly the noise that makes a later diff unreadable.

The rest of the hygiene is short:

- **The checksum database.** `go.sum` pins each module version's hash, and the `go` command checks each module it downloads for the first time against `sum.golang.org`, a public append-only log, so a proxy or an author cannot serve different code for the same version to different people. `go mod verify` checks that the module cache still matches (`all modules verified`).
- **Upgrades are deliberate.** Minimal version selection (the [packages and naming lesson](/learn/go/the-go-way/packages-and-naming) explains it) builds with the minimum version every requirement allows, never "latest", so a build does not change because someone published a release. The flip side is that nothing upgrades unless you do: Dependabot or Renovate opens the pull requests, CI judges them, and `govulncheck` says which ones are urgent.
- **Licences.** A licence check (`go-licenses` or your organisation's scanner) belongs in CI for anything you distribute.
- **What is in a binary.** `go version -m ./bin` prints the Go version, every dependency with its checksum, and the build settings stamped into the binary, the first thing to read during an incident about "which version is deployed". Go builds are designed to be reproducible: the same source, toolchain and settings give the same bytes, and `-trimpath` removes local paths so that two machines agree. Shipping binaries, and stamping versions into them, belongs to the next module.
- **Pin your tools.** Since Go 1.24, `go get -tool honnef.co/go/tools/cmd/staticcheck@v0.8.2` records a `tool` line in `go.mod`, and `go tool staticcheck ./...` runs exactly that version, for every developer and in CI. The cost: the tool's own dependencies join your module graph (six requirements for staticcheck here), and minimal version selection can raise a shared one such as `golang.org/x/tools` for your code too. golangci-lint's documentation recommends installing its release binary rather than building it with `go`; pin it by version in CI instead.

## A CI recipe

Here is the pipeline this course recommends for a Go service on GitHub Actions. Every command in it was run on a sample module with the pinned tools; `actionlint` reports no problems in the file.

```yaml
name: ci
on:
  push:
    branches: [main]
  pull_request:

permissions:
  contents: read

jobs:
  check:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v7
      - uses: actions/setup-go@v7
        with:
          go-version-file: go.mod # the toolchain the module declares; caches modules and builds
      - name: Formatted
        run: test -z "$(gofmt -l .)" || { gofmt -l .; exit 1; }
      - name: go.mod and go.sum are tidy
        run: go mod tidy -diff
      - name: go vet
        run: go vet ./...
      - name: staticcheck (pinned by the tool line in go.mod)
        run: go tool staticcheck ./...
      - name: Tests
        run: go test -race -shuffle=on -coverprofile=cover.out ./...
      - name: Coverage
        run: go tool cover -func=cover.out | tail -1
      - name: Vulnerabilities
        run: go run golang.org/x/vuln/cmd/govulncheck@v1.11.0 ./...

  build:
    runs-on: ubuntu-latest
    strategy:
      matrix:
        target: [linux/amd64, linux/arm64, darwin/arm64, windows/amd64]
    steps:
      - uses: actions/checkout@v7
      - uses: actions/setup-go@v7
        with:
          go-version-file: go.mod
      - name: Build ${{ matrix.target }}
        run: GOOS="${TARGET%/*}" GOARCH="${TARGET#*/}" go build -trimpath ./...
        env:
          TARGET: ${{ matrix.target }}
```

For golangci-lint instead of the vet and staticcheck steps, use `golangci/golangci-lint-action@v9` with `version: v2.16.0` and the configuration above; it runs both. The choices in the recipe:

- **`-race`** finds data races that tests trigger. It needs cgo and a C compiler, which GitHub's Ubuntu runners have, and its documentation puts the cost at 2 to 20 times the execution time. **`-shuffle=on`** runs tests in a random order and prints the seed, so tests that depend on each other's leftovers fail where you can reproduce them (`-shuffle=<seed>`).
- **Coverage is printed, not gated**, for the reason given below.
- **`govulncheck` on every run**, because the vulnerability database changes even when your code does not. Many teams also run it on a schedule so that a new advisory finds them without a push.
- **Caching.** `setup-go` restores the module cache and the build cache, keyed on `go.mod`. It matters more for linters than for compiling: on `golang.org/x/text` (63 packages), with 8 threads, `staticcheck` took 4.4 s with a cold cache and 0.4 s with a warm one, golangci-lint 4.0 s and 0.9 s.
- **Under five minutes.** With warm caches the linters take seconds, so `go test -race` is what grows. Keep the job under five minutes by moving slow integration tests to a separate job (the [testing with dependencies lesson](/learn/go/testing-and-tooling/testing-with-dependencies) covers them), and by running jobs in parallel rather than adding steps to one.

**Pre-commit, CI, editor.** The editor is the first gate: gopls runs vet's analyzers, `nilness`, `unusedwrite` and more than half of staticcheck's checks as you type, and formats on save. A pre-commit hook is optional and should be fast (`gofmt -l`, `go vet` on the changed packages); anything slower makes people skip hooks. CI is the only gate that cannot be skipped, so everything that matters runs there. The [CI/CD and deployment lesson](/learn/senior-craft/software-craft/ci-cd-and-deployment) covers the pipeline beyond the build: environments, rollouts and rollbacks.

## What the community settled on, and where it still argues

Settled: `gofmt` (or `goimports`) on every file, checked in CI; `go vet` clean; staticcheck's defaults clean; `govulncheck` in CI; `go mod tidy` as a no-op check; suppressions that name the check and give a reason. Effective Go, Go Proverbs, the `go` command's documentation and staticcheck's documentation are the sources.

The arguments:

- **vet and staticcheck, or golangci-lint?** The first camp runs the two tools the Go team and staticcheck's author maintain, with no configuration to argue about; the second wants errcheck, bodyclose and the rest in one run. **This course's position:** every module runs `go vet` and staticcheck's defaults, pinned; a service that talks to HTTP and databases adds golangci-lint with the small configuration above (which then runs vet and staticcheck itself), settings that report every finding, and `nolintlint`. Never "enable all".
- **Which ST checks to adopt.** Google's style guide and Go Code Review Comments agree on initialisms and receiver names, so ST1003 and ST1016 are cheap wins in new code; the doc-comment checks (ST1000, ST1020 to ST1022) matter for libraries with external users and are noise in a service's internal packages.
- **Coverage gates.** Some teams fail builds under a threshold; others report coverage and review the trend. The course sides with reporting: a threshold rewards tests written for the number.

## When to break the rule

- **Generated code** (protobuf, sqlc, mocks) is not yours to lint. golangci-lint skips files with the standard `// Code generated ... DO NOT EDIT.` header by default (an `errcheck` finding vanished when the header was added); do not hand-edit generated code to satisfy a linter.
- **A migration in progress.** Turning on a new check over an old codebase, report only new findings for a while (golangci-lint's `new-from-rev` setting) rather than suppressing hundreds of old ones line by line.
- **Prototypes and one-off scripts** need `gofmt` and `go vet`, which are free, and not the rest.

## How it fails in production

**A service slowly runs out of connections.** Symptom: latency rises over hours, `dial tcp` errors appear, restarts fix it. Diagnosis: a goroutine dump shows readers parked in the HTTP transport; an `http.Response.Body` is never closed on one path, so connections are never returned to the pool. Fix: `defer resp.Body.Close()` after the error check, and `bodyclose` in the linter set so it cannot come back.

**A silenced finding becomes an outage.** Symptom: invalid orders are accepted, or valid ones rejected, and the code "has been linted". Diagnosis: a `//lint:ignore` or bare `//nolint` on the line, added to get a pull request through, over a correct finding. Fix: remove it, fix the cause, require specific suppressions with reasons (`nolintlint`, staticcheck's own rules), and review suppressions like code.

**A dependency advisory lands on a Friday.** Symptom: a scanner reports dozens of CVEs across the dependency tree and nobody knows which matter. Diagnosis: module-level scanning reports versions, not reachability. Fix: `govulncheck`, which here separated the one reachable vulnerability from the two that were not, and a habit of upgrading regularly so the fix is a small version step.

## What a reviewer flags

- **A struct holding a `sync.Mutex` with value receivers.** Fix: pointer receivers throughout; `copylocks` reports it.
- **`ctx, _ := context.WithTimeout(...)`.** Fix: `defer cancel()`; `lostcancel` reports it.
- **A `//lint:ignore` or `//nolint` without a specific check and a reason.** Fix: name it and say why, or fix the code.
- **A suppression of a correctness check (SA, `errcheck`, `bodyclose`).** Fix: assume the linter is right until you can say exactly why it is not.
- **An unpinned linter in CI** (`@latest`). Fix: a version in the workflow or a `tool` line in `go.mod`.
- **A `.golangci.yml` with `default: all`.** Fix: `standard` plus the few that find bugs in your code.
- **`go.mod` changes in a pull request without `go mod tidy`.** Fix: the tidy check in CI.
- **An ignored `govulncheck` finding.** Fix: upgrade, or record why the call is safe and when it will be revisited.

## Exercises

These two exercises are graded by exactly the tools in this lesson: the tests, `go vet`, and staticcheck with its defaults plus the checks an exercise lists.

```exercise
id: cart-lint-findings
title: "Make it idiomatic: clear every vet and staticcheck finding"
prompt: |
  The cart works and every test passes. The linters disagree: `go vet`
  reports two findings and staticcheck five, from four different checks,
  once this exercise adds two of staticcheck's opt-in style checks to its
  defaults: ST1003 (identifier names, so initialisms such as `ID` are
  written in capitals) and ST1016 (one receiver name per type).

  Clear them all by changing the code, without changing what it does: a
  method that copies the cart's lock, a context whose cancel function is
  thrown away, an error string written like a sentence, an `if` that
  returns `true` or `false`, and two names. Do not suppress anything with
  `//lint:ignore`: every one of these findings is right, and the judge
  here counts a suppression as a finding of its own.

  Done when the tests still pass and `go vet` and staticcheck are quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"fmt"
    	"sync"
    	"time"
    )

    // Cart holds the quantities a customer has chosen, by SKU. It is safe for
    // concurrent use.
    type Cart struct {
    	mu    sync.Mutex
    	items map[string]int
    }

    // NewCart returns an empty cart.
    func NewCart() *Cart {
    	return &Cart{items: map[string]int{}}
    }

    // Add puts qty units of a SKU in the cart.
    func (c *Cart) Add(skuId string, qty int) error {
    	if qty <= 0 {
    		return errors.New("Quantity must be positive.")
    	}
    	c.mu.Lock()
    	defer c.mu.Unlock()
    	c.items[skuId] += qty
    	return nil
    }

    // Has reports whether the cart holds at least one unit of sku.
    func (cart Cart) Has(sku string) bool {
    	cart.mu.Lock()
    	defer cart.mu.Unlock()
    	if cart.items[sku] > 0 {
    		return true
    	}
    	return false
    }

    // Total prices every item and returns the cart's total in cents. Pricing
    // gives up after two seconds.
    func (c *Cart) Total(ctx context.Context, price func(ctx context.Context, sku string) (int, error)) (int, error) {
    	ctx, _ = context.WithTimeout(ctx, 2*time.Second)
    	c.mu.Lock()
    	defer c.mu.Unlock()
    	total := 0
    	for sku, qty := range c.items {
    		p, err := price(ctx, sku)
    		if err != nil {
    			return 0, fmt.Errorf("pricing %s: %w", sku, err)
    		}
    		total += p * qty
    	}
    	return total, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"context"
    	"errors"
    	"testing"
    )

    // prices is a fake price list; an unknown SKU fails to price.
    func prices(list map[string]int) func(context.Context, string) (int, error) {
    	return func(ctx context.Context, sku string) (int, error) {
    		if _, ok := ctx.Deadline(); !ok {
    			return 0, errors.New("pricing called without a deadline")
    		}
    		p, ok := list[sku]
    		if !ok {
    			return 0, errors.New("no price for " + sku)
    		}
    		return p, nil
    	}
    }

    func TestAddedItemsAreInTheCart(t *testing.T) {
    	c := NewCart()
    	if err := c.Add("tea", 2); err != nil {
    		t.Fatalf("Add(%q, 2) = %v, want nil", "tea", err)
    	}
    	if !c.Has("tea") {
    		t.Errorf("Has(%q) = false after Add, want true", "tea")
    	}
    	if c.Has("coffee") {
    		t.Errorf("Has(%q) = true, want false: it was never added", "coffee")
    	}
    }

    func TestAddRejectsANonPositiveQuantity(t *testing.T) {
    	c := NewCart()
    	for _, qty := range []int{0, -1} {
    		if err := c.Add("tea", qty); err == nil {
    			t.Errorf("Add(%q, %d) = nil, want an error", "tea", qty)
    		}
    	}
    	if c.Has("tea") {
    		t.Errorf("Has(%q) = true after rejected adds, want false", "tea")
    	}
    }

    func TestTotalPricesEveryItem(t *testing.T) {
    	c := NewCart()
    	_ = c.Add("tea", 2)
    	_ = c.Add("cake", 1)
    	_ = c.Add("tea", 1)
    	got, err := c.Total(context.Background(), prices(map[string]int{"tea": 250, "cake": 400}))
    	if err != nil || got != 1150 {
    		t.Errorf("Total = %d, %v; want 1150, nil", got, err)
    	}
    }

    func TestTotalReportsAnItemItCannotPrice(t *testing.T) {
    	c := NewCart()
    	_ = c.Add("tea", 1)
    	_ = c.Add("unicorn", 1)
    	if got, err := c.Total(context.Background(), prices(map[string]int{"tea": 250})); err == nil {
    		t.Errorf("Total = %d, nil; want an error for the unpriced SKU", got)
    	}
    }

    func TestTotalOfAnEmptyCartIsZero(t *testing.T) {
    	got, err := NewCart().Total(context.Background(), prices(nil))
    	if err != nil || got != 0 {
    		t.Errorf("Total of an empty cart = %d, %v; want 0, nil", got, err)
    	}
    }
lints: [ST1003, ST1016]
hints:
  - "Read each finding's message: every one names the line and the fix. `Has passes lock by value` means the receiver is a copy of the cart."
  - "`context.WithTimeout` returns a context and a cancel function; `defer cancel()` releases the timer on every return path."
  - "Go error strings start lower-case and have no final punctuation, because callers wrap them: `adding to cart: quantity must be positive`."
```

```exercise
id: suppressed-findings
title: "Fix it: two suppressions that hid two bugs"
prompt: |
  `Submit` validates an order and reserves its stock. Staticcheck found two
  problems in it, and someone silenced both with `//lint:ignore` and a
  reason that sounded plausible in review. Both findings were right: a
  valid order is rejected with an error that prints as `<nil>`, and a
  failed reservation is reported as success. The tests show both.

  Remove the suppressions and fix what each finding pointed at, keeping
  `Submit`'s documented behaviour. The suppressions have to go: the judge
  here counts every `//lint:ignore` as a finding of its own, and staticcheck
  itself reports one that no longer matches anything, so a fix that leaves
  them in place fails the lint check.

  Done when the tests pass and staticcheck is quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"fmt"
    	"strings"
    )

    // Order is a request to buy Qty units of SKU.
    type Order struct {
    	SKU string
    	Qty int
    }

    // ValidationError lists every problem found in an order.
    type ValidationError struct {
    	Problems []string
    }

    func (e *ValidationError) Error() string {
    	return "invalid order: " + strings.Join(e.Problems, "; ")
    }

    // add records a problem, creating the error on first use.
    func (e *ValidationError) add(problem string) *ValidationError {
    	if e == nil {
    		e = &ValidationError{}
    	}
    	e.Problems = append(e.Problems, problem)
    	return e
    }

    // validate returns a *ValidationError listing every problem with o, or nil.
    func validate(o Order) error {
    	var verr *ValidationError
    	if o.SKU == "" {
    		verr = verr.add("missing SKU")
    	}
    	if o.Qty <= 0 {
    		verr = verr.add("quantity must be positive")
    	}
    	return verr
    }

    // Submit validates o and, if it is valid, reserves its stock. It returns the
    // *ValidationError for an invalid order and the reservation's error, wrapped,
    // if reserving fails.
    func Submit(o Order, reserve func(sku string, qty int) error) error {
    	//lint:ignore SA4023 validate returns nil when the order is valid
    	if err := validate(o); err != nil {
    		return err
    	}
    	if err := reserve(o.SKU, o.Qty); err != nil {
    		//lint:ignore SA4006,SA4017 the reservation service logs its own failures
    		err = fmt.Errorf("reserving %d of %s: %w", o.Qty, o.SKU, err)
    	}
    	return nil
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"testing"
    )

    // stock is a fake reservation service that records what it reserved.
    type stock struct {
    	reserved map[string]int
    	fail     error
    }

    func (s *stock) reserve(sku string, qty int) error {
    	if s.fail != nil {
    		return s.fail
    	}
    	if s.reserved == nil {
    		s.reserved = map[string]int{}
    	}
    	s.reserved[sku] += qty
    	return nil
    }

    func TestSubmitAcceptsAValidOrder(t *testing.T) {
    	var s stock
    	if err := Submit(Order{SKU: "tea", Qty: 2}, s.reserve); err != nil {
    		t.Fatalf("Submit(valid order) = %v (%T), want nil", err, err)
    	}
    	if s.reserved["tea"] != 2 {
    		t.Errorf("reserved %d of %q, want 2", s.reserved["tea"], "tea")
    	}
    }

    func TestSubmitListsEveryProblem(t *testing.T) {
    	var s stock
    	err := Submit(Order{}, s.reserve)
    	var verr *ValidationError
    	if !errors.As(err, &verr) {
    		t.Fatalf("Submit(Order{}) = %v, want a *ValidationError", err)
    	}
    	if len(verr.Problems) != 2 {
    		t.Errorf("problems = %q, want 2: the missing SKU and the quantity", verr.Problems)
    	}
    	if len(s.reserved) != 0 {
    		t.Errorf("reserved %v for an invalid order, want nothing", s.reserved)
    	}
    }

    func TestSubmitReportsAFailedReservation(t *testing.T) {
    	outOfStock := errors.New("out of stock")
    	s := stock{fail: outOfStock}
    	err := Submit(Order{SKU: "tea", Qty: 2}, s.reserve)
    	if !errors.Is(err, outOfStock) {
    		t.Fatalf("Submit with a failing reservation = %v, want an error wrapping %q", err, outOfStock)
    	}
    	if want := "reserving 2 of tea: out of stock"; err.Error() != want {
    		t.Errorf("error message = %q, want %q", err.Error(), want)
    	}
    }

    func TestValidateReturnsANilInterfaceForAValidOrder(t *testing.T) {
    	if err := validate(Order{SKU: "tea", Qty: 1}); err != nil {
    		t.Errorf("validate(valid order) = %#v, want a nil error: a nil *ValidationError in an error is not nil", err)
    	}
    }
hints:
  - "Delete the two directives and read what staticcheck says: SA4023, a comparison with nil that is always true, and SA4006, a value that is never used."
  - "An interface holding a nil `*ValidationError` is not a nil `error`. `validate` must return a literal `nil` when there are no problems."
  - "`err = fmt.Errorf(...)` builds the wrapped error and then drops it. What should `Submit` do with it?"
```

## Senior signals

- You treat vet and staticcheck findings as part of "it compiles", and you know `go test` runs only eleven of vet's analyzers.
- You pin every tool's version, in CI and in `go.mod`, and upgrade the linters with Go.
- You suppress a finding only with the check's name and a reason, and you treat a suppressed correctness check as a bug report.
- You can say what golangci-lint adds over vet and staticcheck (errcheck, bodyclose, errorlint), what it hides by default, and why "enable all" fails.
- You run `govulncheck` because it reports reachable vulnerabilities, and you upgrade dependencies on purpose because minimal version selection never does it for you.
- You keep CI under five minutes with caches and parallel jobs, and leave formatting and quick analysis to the editor.

## Check yourself

```quiz
- q: |-
    `Stock` holds a `sync.Mutex`. This method is added and `go test ./...` passes. What does `go vet` say?

    ```go
    func (s Stock) Report(sku string) {
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	log.Printf("%s: %d units left", sku, s.units[sku])
    }
    ```
  options: ["That `defer` inside a method costs an allocation", "`Report passes lock by value`: the receiver copies the mutex", "Nothing, because `go test` already ran vet and it passed", "`log.Printf format %s has arg of wrong type`"]
  answer: 1
  explanation: >-
    go test runs only a high-confidence subset of vet (atomic, bools, buildtag, directive, errorsas, ifaceassert, nilfunc, printf, stdversion, stringintconv, tests), and copylocks is not in it. go vet runs the full default suite and reports that the value receiver copies Stock, mutex included, so Report locks a copy no other goroutine holds. The format string here is correct, and vet has no analyzer about defer's cost.
- q: >-
    A colleague adds `//lint:ignore SA4006 kept for debugging` above a line staticcheck flagged. A month later the line is rewritten and no longer triggers SA4006. What happens on the next staticcheck run?
  options: ["Staticcheck reports that the directive matched nothing", "Staticcheck ignores SA4006 for the whole file from then on", "The build fails, because directives must match a finding", "Nothing: the directive is now a harmless comment"]
  answer: 0
  explanation: >-
    Staticcheck reports a line-level directive that suppressed nothing: "this linter directive didn't match anything; should it be removed?" That keeps suppressions from outliving their reasons. Only //lint:file-ignore applies to a whole file, and a directive never affects compilation.
- q: |-
    Which of these does `go vet` on Go 1.27 report, for a module whose `go.mod` says `go 1.27`?

    ```go
    for _, v := range vals {
    	wg.Add(1)
    	go func() {
    		defer wg.Done()
    		mu.Lock()
    		total += v
    		mu.Unlock()
    	}()
    }
    ```
  options: ["`total` is shared without synchronisation", "`loop variable v captured by func literal`", "`WaitGroup.Add called from inside new goroutine`", "Nothing: each iteration has its own `v`"]
  answer: 3
  explanation: >-
    Since Go 1.22, modules that declare go 1.22 or later get a new loop variable per iteration, so the closure captures that iteration's v and loopclosure stays quiet; with go 1.21 in go.mod the same file is reported. total is guarded by mu, and Add is called before the go statement, which is where the waitgroup analyzer wants it.
- q: >-
    govulncheck reports "Your code is affected by 0 vulnerabilities" and "1 vulnerability in packages you import ... your code doesn't appear to call". What should CI do?
  options: ["Pass, and delete `go.sum` so the version is re-resolved", "Pass, and keep upgrading on the normal schedule", "Fail until a `//nolint` comment acknowledges it", "Fail, because a vulnerable package is in the build"]
  answer: 1
  explanation: >-
    govulncheck analyses calls, and its exit status is 0 here: no path from your code reaches the vulnerable function. The package-level result is worth an upgrade on the normal cadence, since a future change could start calling it. govulncheck has no suppression comments, and go.sum only records checksums; deleting it changes no version.
- q: >-
    A team enables golangci-lint with gosec next to bodyclose. A response body leak that bodyclose found last week no longer appears in the output, though the code is unchanged. Why?
  options: ["The leak was fixed by a newer Go version", "One finding per line is shown, and gosec has one there", "gosec disables bodyclose when both are enabled", "bodyclose only runs when its result is cached"]
  answer: 1
  explanation: >-
    golangci-lint shows one issue per line by default (uniq-by-line), and stops at 3 issues with the same text and 50 per linter. A gosec finding on the http.Get line hid the bodyclose finding there; measured with four optional linters added, the same files gave 7 issues with the default and 10 with uniq-by-line off. Linters do not disable each other, and caching does not change results.
```
