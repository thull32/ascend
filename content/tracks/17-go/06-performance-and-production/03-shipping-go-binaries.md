---
slug: shipping-go-binaries
title: "Shipping Go binaries: one static file, stamped, small and self-contained"
description: What go build really produces and when cgo quietly makes it dynamic, cross-compilation, build tags, reproducible builds and what the toolchain stamps into a binary, version endpoints from ReadBuildInfo against -ldflags -X, binary size measured, scratch against distroless against alpine, PID 1 and SIGTERM in a container, and go:embed.
minutes: 50
difficulty: medium
tags: [go, golang, static-binary, cgo, cross-compilation, build-tags, reproducible-builds, buildinfo, docker, distroless, go-embed, deployment]
---
A Python service ships as an environment: an interpreter, a virtualenv of wheels built for that interpreter and libc, and the source, in an image whose Dockerfile keeps the three in agreement:

```dockerfile
FROM python:3.13-slim
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
COPY . .
CMD ["gunicorn", "app:app", "--bind", "0.0.0.0:8080"]
```

The first Go service a Python engineer ships keeps that shape: the image is the toolchain, the source is copied in, and the program finds its files and its version in its environment:

```dockerfile
FROM golang:1.27.5
WORKDIR /app
COPY . .
RUN go build -o server .
CMD ["./server"]
```

```go
func main() {
	version := os.Getenv("APP_VERSION")           // the deploy script sets it, usually
	page, err := os.ReadFile("static/index.html") // relative to the working directory
	if err != nil {
		log.Fatal(err)
	}
	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) { w.Write(page) })
	http.HandleFunc("/version", func(w http.ResponseWriter, r *http.Request) { w.Write([]byte(version)) })
	log.Fatal(http.ListenAndServe(":8080", nil))
}
```

It works, and it ships the build instead of the program. Measured on this lesson's machine (Go 1.27.5, Docker 29.8.1, a 32-thread Ryzen 9 9950X3D under WSL2), for a small `net/http` service: the image is **1.12 GB**, of which the program is 10 MB, and one layer is **98 MB of build cache**; the process runs as root; the binary is dynamically linked against glibc, so moved to a smaller image it fails with `exec /server: no such file or directory`; `/version` reports whatever the deploy script remembered to set; and started from any directory but `/app`, it exits with `open static/index.html: no such file or directory`.

The review comment is one line: "Ship the binary, not the build." A Go program can be one file that carries its runtime, its assets and its own identity, runs from a 3.8 MB image as a non-root user, and says which commit it was built from. This lesson shows how, and what each step costs.

## What `go build` produces, and when cgo makes it dynamic

A Go executable contains its own runtime (scheduler, garbage collector, allocator) and every package it imports, linked by Go's own linker. On Linux, pure Go code makes system calls directly, so it needs nothing from the C library. That is where "Go makes static binaries" comes from, and it is true only when cgo is not involved.

cgo is on by default whenever the go command finds a C compiler (`go env CGO_ENABLED` prints `1` on a machine with `gcc`, and in every `golang` Docker image), and two standard packages use it then. `net` has a pure Go DNS resolver and one that calls libc; its documentation's "Name Resolution" section prefers the Go one, "because a blocked DNS request consumes only a goroutine", but links both. `os/user` parses `/etc/passwd` in pure Go, or calls libc "when cgo is available". Either links the binary against glibc. The same service, built two ways:

```text
$ go build -o bin/default .
$ file bin/default
bin/default: ELF 64-bit LSB executable, x86-64, version 1 (SYSV), dynamically linked, interpreter /lib64/ld-linux-x86-64.so.2, Go BuildID=…, BuildID[sha1]=…, with debug_info, not stripped
$ ldd bin/default
	linux-vdso.so.1 (0x000076c5e34ad000)
	libc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x000076c5e3200000)
	/lib64/ld-linux-x86-64.so.2 (0x000076c5e34af000)

$ CGO_ENABLED=0 go build -o bin/static .
$ file bin/static
bin/static: ELF 64-bit LSB executable, x86-64, version 1 (SYSV), statically linked, Go BuildID=…, BuildID[sha1]=…, with debug_info, not stripped
$ ldd bin/static
	not a dynamic executable
```

Nothing in the service mentions C. The dynamic binary runs on any glibc system and fails in `scratch` or Alpine, which have no `/lib64/ld-linux-x86-64.so.2`; the kernel reports the missing interpreter as a missing file:

```text
$ docker run --rm -v $PWD/bin/default:/shipdemo:ro shipdemo:scratch
exec /shipdemo: no such file or directory
```

`CGO_ENABLED=0` turns cgo off for the whole build: both packages fall back to pure Go, and a package that truly needs C fails to compile, which is when you want to find out. The tags `netgo` and `osusergo` select only those two packages' pure Go versions (`-tags netgo,osusergo` also gave a static binary here). For a service, set `CGO_ENABLED=0` and make cgo a decision someone takes on purpose; `go version -m` shows which way an artifact was built.

## Cross-compilation is two environment variables

The Go toolchain is a cross-compiler for every target it supports: `GOOS` and `GOARCH` choose one, and `go tool dist list` names all 47 on Go 1.27.5, including `wasip1/wasm`, where this track's exercises run. The same service, built on this x86-64 Linux machine with `CGO_ENABLED=0 GOOS=… GOARCH=… go build -trimpath -ldflags="-s -w"`:

| Target | Size | `file` says |
|---|---|---|
| `linux/amd64` | 6,860,960 bytes | ELF 64-bit LSB executable, x86-64, statically linked, stripped |
| `linux/arm64` | 6,357,152 bytes | ELF 64-bit LSB executable, ARM aarch64, statically linked, stripped |
| `darwin/arm64` | 6,489,874 bytes | Mach-O 64-bit arm64 executable, flags:<\|DYLDLINK\|PIE> |
| `windows/amd64` | 7,060,992 bytes | PE32+ executable (console) x86-64, for MS Windows |

The first build for a new target took 5 to 11 seconds, compiling the standard library for it; later ones took about half a second. No SDK, sysroot or emulator was involved. "Static" is a Linux idea: on macOS Go always links the system's `libSystem` dynamically (the `DYLDLINK` flag), Apple's only supported interface to the kernel, which every Mac has.

Cross-compilation stops being free once cgo is involved. The go command turns cgo off when the target differs from the host (`GOARCH=arm64 go env CGO_ENABLED` prints `0`), so a package that imports `"C"` has no files to build:

```text
$ GOARCH=arm64 go build .
package example.com/cgodemo: build constraints exclude all Go files in /…/cgodemo
$ CGO_ENABLED=1 GOARCH=arm64 go build .
# runtime/cgo
gcc_arm64.S: Assembler messages:
gcc_arm64.S:30: Error: no such instruction: `stp x29,x30,[sp,'
```

Forcing cgo on hands ARM64 assembly to the host's x86-64 `gcc`. Cross-compiling cgo needs a C cross-compiler (`CC=aarch64-linux-gnu-gcc`, or `zig cc`), the target's headers and libraries, and usually an emulator for tests. That is the strongest practical argument for pure Go services: an Apple Silicon laptop builds the `linux/amd64` production binary with one command.

## Build tags and file names

A build constraint decides whether a file is in the package for a given build. `go help buildconstraint` is the reference: a `//go:build` line before the package clause, followed by a blank line, holding an expression over tags with `&&`, `||` and `!`. The satisfied tags are the target's `GOOS` and `GOARCH`, `unix`, `cgo` when enabled, `go1.N` for each release so far, feature levels such as `amd64.v3`, and whatever you pass with `-tags`.

File names carry constraints too: a name ending in `_linux.go`, `_arm64.go` or `_linux_arm64.go` builds only for that target, and `_test.go` only under `go test`. Platform code is a pair of files:

```go
// limits_linux.go: built only when GOOS=linux, from the file name alone.
package limits

import "syscall"

// OpenFiles reports the process's soft limit on open file descriptors.
func OpenFiles() (uint64, error) {
	var r syscall.Rlimit
	if err := syscall.Getrlimit(syscall.RLIMIT_NOFILE, &r); err != nil {
		return 0, err
	}
	return r.Cur, nil
}
```

with a `limits_other.go` beside it that starts `//go:build !linux` and returns an error. The toolchain makes the choice; `if runtime.GOOS == "linux"` at run time would still have to compile the Linux-only `syscall` calls for Windows.

Tags you invent serve two purposes. **Integration tests** that need a real database stay out of `go test ./...`, and CI runs them on purpose with `go test -tags integration ./...`:

```go fragment
//go:build integration

package store_test
```

**Feature tags** compile code in or out of the binary: debug endpoints, a FIPS-only crypto path, a fake payment provider for demos. Write them as a pair, `//go:build !nopprof` and `//go:build nopprof`, so the default build has the feature. Keep them few: each one doubles the programs your package can be, and a combination CI never builds eventually stops compiling.

Code from before Go 1.17 uses `// +build`, where a space meant OR and a comma AND; `gofmt` adds the equivalent `//go:build` line:

```text
$ gofmt -d old.go
diff old.go.orig old.go
--- old.go.orig
+++ old.go
@@ -1,3 +1,4 @@
+//go:build (linux && amd64) || darwin
 // +build linux,amd64 darwin
```

The old line can go once the module's `go` line is 1.17 or later. A constraint after the package clause is rejected (`misplaced compiler directive` from the compiler, `misplaced //go:build comment` from `go vet`). A misspelled tag, `//go:build integation`, is the quiet failure: the file is excluded from every build, its tests never run, and no tool says so.

## What the toolchain stamps into a binary

Since Go 1.18 every binary built in module mode records how it was built (release notes, "Version Control Information in Binaries"): the module and every dependency with its checksum, the build flags and tags, whether cgo was on, and, inside a Git, Mercurial, Fossil or Bazaar checkout, the revision, commit time and whether the tree was modified. `go version -m` reads it from any Go binary:

```text
$ go version -m bin/shipdemo
bin/shipdemo: go1.27.5
	path	example.com/shipdemo
	mod	example.com/shipdemo	v0.4.1
	dep	golang.org/x/sync	v0.25.0	h1:dJnifr0nMV8/SBnBvdo4eSGGnrc3O4FFx6IqvtLcmRs=
	build	-buildmode=exe
	build	-compiler=gc
	build	-trimpath=true
	build	CGO_ENABLED=0
	build	GOARCH=amd64
	build	GOOS=linux
	build	GOAMD64=v1
	build	vcs=git
	build	vcs.revision=02bea6b80e5770658fcb79397206f718d62032d8
	build	vcs.time=2026-12-13T09:54:52Z
	build	vcs.modified=false
```

Since Go 1.24 the `mod` line is a real version: `go build` "now sets the main module's version in the compiled binary based on the version control system tag and/or commit", adding `+dirty` for uncommitted changes. One repository, three builds:

| Checkout | `mod` line |
|---|---|
| Exactly at tag `v0.3.1`, clean | `v0.3.1` |
| One commit after the tag | `v0.3.2-0.20261213094435-6cc53e078524` |
| Same commit, one file edited | `v0.3.2-0.20261213094435-6cc53e078524+dirty` |

`-buildvcs` controls this. The default, `auto`, stamps when the main package, its module and the current directory share a repository, and on Go 1.27.5 it stays silent when it cannot: with no `git` on `PATH` the build succeeded and said `(devel)`. `-buildvcs=true` makes that an error (`error obtaining VCS status: exec: "git": executable file not found in $PATH`), which a release build wants.

### Reproducible builds

A build is reproducible when the same source gives the same bytes, so anyone can check a published binary against its source. Go 1.21 was the first toolchain whose own releases are bit-for-bit reproducible (Russ Cox, ["Perfectly Reproducible, Verified Go Toolchains"](https://go.dev/blog/rebuild), 2023), and your binaries can be too once the varying inputs are gone. The first is the build directory: without `-trimpath`, absolute source paths are recorded for tracebacks and debug information. One commit, cloned into two directories, built in each (SHA-256):

| | Directory A | Directory B |
|---|---|---|
| `go build` | `1da284de…` | `f0932d98…` |
| `go build -trimpath` | `26b66d71…` | `26b66d71…` |

`-trimpath` records `example.com/shipdemo/main.go` instead of `/home/you/src/shipdemo/main.go`, The other inputs are the toolchain version (pin it in `go.mod` and in the builder image tag), cgo and its C toolchain, and anything injected with `-ldflags -X`: a build timestamp makes every build unique, and `vcs.time` already records the commit time.

Dependencies are already pinned: `go.sum` holds a hash of every module version, checked against the public checksum database on first download, and since Go 1.16 build commands act as if `-mod=readonly` were set, failing rather than changing `go.mod` or `go.sum`. `GOFLAGS=-mod=readonly` in CI restates the default; add `go mod tidy -diff` (Go 1.23), which fails if the files are untidy, and `go mod verify`. Vendoring (`go mod vendor`, committed) makes `-mod=vendor` the default and the build offline; [vet, staticcheck and CI](/learn/go/testing-and-tooling/vet-staticcheck-and-ci) weighs that against its diff noise.

## Version stamping: read the binary, and when to use `-X`

The opening's `/version` asked the environment which build it was. The binary already knows: `runtime/debug.ReadBuildInfo` returns what `go version -m` prints, for the running program:

```go
// versionHandler reads the build information once, at start-up: it cannot
// change while the process runs.
func versionHandler() http.Handler {
	body := map[string]string{"go": runtime.Version()}
	if info, ok := debug.ReadBuildInfo(); ok {
		body["version"] = info.Main.Version // "v0.3.1", a pseudo-version, or "(devel)"
		for _, s := range info.Settings {
			switch s.Key {
			case "vcs.revision", "vcs.time", "vcs.modified":
				body[s.Key] = s.Value
			}
		}
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(body)
	})
}
```

From the container built later in this lesson:

```text
$ curl -s localhost:47081/version
{"go":"go1.27.5","vcs.modified":"false","vcs.revision":"02bea6b80e5770658fcb79397206f718d62032d8","vcs.time":"2026-12-13T09:54:52Z","version":"v0.4.1"}
```

Nobody had to remember anything, and the answer cannot drift from the running bytes. Read it defensively: `ok` is false without module support, a test binary's module is `(devel)` with no VCS settings, and a revision need not be 40 characters (the exercise is exactly this).

The older mechanism is the linker's `-X`, which overwrites a package-level string at link time:

```go
// version is replaced at link time:
//
//	go build -ldflags "-X main.version=v0.3.1"
//
// The variable must be a package-level string, and the name must be the
// package's import path ("main" for a command) followed by the variable's.
var version = "dev"
```

It is still right in three cases. **The build has no repository**: a Docker build whose `.dockerignore` excludes `.git`, a sensible choice for a large history, stamps nothing and says `(devel)`, so CI passes the commit in (`--build-arg REVISION=$GITHUB_SHA`, then `-ldflags "-X main.revision=${REVISION}"`). This platform does exactly that in Rust: its Dockerfile turns Railway's commit into an `ASCEND_BUILD_ID` build argument compiled into the binary, because `.git` is not in its build context either. **The version is not a Git tag** (a release-train name, one of many services in a monorepo), or **exists only in the pipeline** (a CI build number).

`-X` has one trap, and it is silent: a name that does not match a string variable exactly is ignored.

```text
$ go build -ldflags "-X main.version=v1.2.3" . && ./ldx
version: v1.2.3
$ go build -ldflags "-X main.Version=v1.2.3" . && ./ldx
version: dev
$ go build -ldflags "-X example.com/ldx.version=v1.2.3" . && ./ldx
version: dev
```

To the linker a command's package is `main`, not its import path; a variable in another package needs the full path (`example.com/ldx/internal/build.version`). Have the release pipeline check the stamped value rather than trust the flag.

## What is in 10 MB, and what `-s -w` costs

A small service is 10 MB because the binary carries its runtime and the metadata Go's tools rely on. `size -A` on the default build, grouped:

| Part | Bytes | Share | Needed at run time for |
|---|---|---|---|
| Machine code (`.text`) | 3,208,753 | 32% | Running |
| `.gopclntab` | 2,534,983 | 25% | Stack traces, panics, profiles, the garbage collector's stack scans |
| DWARF debug information (`.debug_*`) | 2,689,839 | 26% | Nothing: debuggers only |
| ELF symbol table (`.symtab`, `.strtab`) | 561,633 | 6% | Nothing: `nm` and other ELF tools |
| Type descriptors, read-only data, data | 1,147,380 | 11% | Interfaces, reflection, maps, constants |

`.gopclntab` maps a program counter to function, file and line; the runtime uses it to scan stacks for the garbage collector and to print tracebacks, so no flag removes it. The linker's `-s` drops the symbol table and `-w` drops DWARF:

| Build | Bytes |
|---|---|
| `go build`, cgo on | 10,227,252 |
| `CGO_ENABLED=0` | 10,153,523 |
| `+ -trimpath` | 10,107,513 |
| `+ -ldflags="-s -w"` | 6,860,960 (−32%) |
| `+ -tags timetzdata` | 7,270,560 |
| UPX `--best` on the stripped binary | 2,552,740 |

`-s -w` costs less than it sounds. A stripped binary still panics with file and line, from `.gopclntab`; a CPU profile from one still names `main.spin` and `time.runtimeNow`, because the runtime symbolizes its own profiles; `go version -m` still works. What goes: `go tool nm` finds no symbols (6,039 text symbols before), and a debugger such as Delve loses source lines and variables, live or in a core dump. If you debug production with Delve, archive the unstripped build of each release.

UPX compresses the executable and unpacks it into memory at every start. It took the binary from 6.9 MB to 2.6 MB; each start took about 25 ms longer (55 ms against 31 ms to the first answered request, median of five) and resident memory grew by about 0.8 MB (8.2 MB against 7.4 MB), because the unpacked code lives in anonymous memory that cannot be shared or paged back to the file. Registries compress layers anyway, and packed executables are a classic malware-scanner false positive, so most teams skip it outside size-constrained devices.

## Containers: the binary and almost nothing else

A static binary needs so little from its image that the image becomes a list of what you add back. The Dockerfile a reviewer expects:

```dockerfile
# syntax=docker/dockerfile:1

# Build stage: the whole toolchain, thrown away after this stage.
FROM golang:1.27.5 AS build
WORKDIR /src
# Modules first: this layer is reused until go.mod or go.sum changes.
COPY go.mod go.sum ./
RUN go mod download
COPY . .
# The build cache persists between builds on the same builder.
RUN --mount=type=cache,target=/root/.cache/go-build \
    CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /out/shipdemo .

# Runtime stage: the binary, CA certificates, time zones, a non-root user.
FROM gcr.io/distroless/static-debian13:nonroot
COPY --from=build /out/shipdemo /shipdemo
ENV ADDR=:8080
EXPOSE 8080
ENTRYPOINT ["/shipdemo"]
```

Three mechanisms make it fast and small. **Multi-stage**: only what the last stage copies is shipped; the 1 GB toolchain and the source stay behind. **Layer order**: Docker reuses a layer whose instruction and inputs are unchanged, so copying `go.mod` and `go.sum` before `go mod download` keeps modules cached across code changes. **A cache mount** keeps Go's build cache between builds on one builder; Docker's ["Optimize cache usage in builds"](https://docs.docker.com/build/cache/optimize/) says such caches persist across builds and recommends an external registry cache for CI, whose builders are often fresh. After editing one HTML file, the module layer was reused and `go build` took 0.6 seconds, against 6.7 on the first build.

The image is 12.7 MB unpacked and 3.8 MB exported, against 1.12 GB. The base is a choice about what the program needs that a static binary does not bring. A diagnostic program, run in each as uid 65532:

| Base | Unpacked | Exported | Time zones | HTTPS | `user.Current` | Shell |
|---|---|---|---|---|---|---|
| `scratch` | 6.9 MB | 3.0 MB | `unknown time zone Europe/London` | `x509: certificate signed by unknown authority` | fails | none |
| `distroless/static-debian13:nonroot` | 12.7 MB | 3.8 MB | ok | ok | `uid 65532 (nonroot)` | none |
| `alpine:3.23` | 16.0 MB | 6.8 MB | `unknown time zone Europe/London` | ok | fails | `/bin/sh` |

(Unpacked: the layers as `docker history` reports them. Exported: `docker save | wc -c`, close to what a registry stores.) Each column is something to add back on purpose:

- **CA certificates.** Go verifies TLS against system roots such as `/etc/ssl/certs/ca-certificates.crt`. In `scratch` every outbound HTTPS call fails; copy the file from the build stage.
- **Time zones.** `time.LoadLocation` reads the system's zone database, so without one, code that converts to a named zone fails at run time, often in a report run at month end. The image provides it (distroless does; Alpine needs `apk add tzdata`), or the binary does: `import _ "time/tzdata"` (Go 1.15) or `-tags timetzdata`, which cost 409,600 bytes here.
- **A user.** `scratch` runs as root. `USER 65532:65532` needs no `/etc/passwd`; only code that looks itself up (`user.Current`) does.
- **A shell.** Neither `scratch` nor distroless has one, so `docker exec … sh` fails. Debug instead with an ephemeral container sharing the process namespace (`kubectl debug -it <pod> --image=busybox --target=<container>`), distroless's `:debug` tags with a busybox shell, or what the binary exposes (health, `/version`, pprof on an internal port).

```go
package main

import (
	"fmt"
	"time"
	_ "time/tzdata" // the zone database, for images that have none
)

func main() {
	london, err := time.LoadLocation("Europe/London")
	if err != nil {
		panic(err)
	}
	fmt.Println(time.Date(2026, 7, 1, 12, 0, 0, 0, time.UTC).In(london))
}
```

```text
2026-07-01 13:00:00 +0100 BST
```

The `scratch` variant with all three added back (built with `-tags timetzdata`) is 7.5 MB unpacked and 3.2 MB exported:

```dockerfile
FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /out/shipdemo /shipdemo
USER 65532:65532
ENTRYPOINT ["/shipdemo"]
```

musl against glibc, the argument Python teams have about Alpine, does not touch a static Go binary, which uses neither. With cgo it does: a glibc-linked binary will not run on Alpine. Then use `distroless/cc` or Debian slim.

### PID 1 and SIGTERM

In a container your binary is PID 1, and the orchestrator stops it with SIGTERM, waits a grace period, then sends SIGKILL. The kernel does not apply a signal's default action to a namespace's PID 1 unless the process has installed a handler (SIGKILL aside), which is why a shell as PID 1 ignores SIGTERM. Go is different: the runtime installs handlers, and the `os/signal` documentation ("Default behavior of signals in Go programs") says SIGTERM "causes the program to exit". Measured: a server with no signal handling exited at once under `docker stop`, status 143, dropping whatever was in flight. Draining is the program's job: `signal.NotifyContext` and an ordered `Shutdown`, from [concurrency in production](/learn/go/concurrency/concurrency-in-production) and [structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection). This lesson's service logged `shutting down` and exited 0.

The image can still break it. An entrypoint that runs the binary as a child (`sh -c '/shipdemo; …'`, a script without `exec`) makes the shell PID 1. Measured: the shell did not forward SIGTERM, `docker stop` waited out its 10 seconds and sent SIGKILL (exit 137, 12.8 seconds), and the service never logged `shutting down`. Use the exec form, `ENTRYPOINT ["/shipdemo"]`, or end the script with `exec /shipdemo "$@"`. A program that starts child processes also needs a reaper as PID 1: `docker run --init` (tini).

The container's CPU and memory limits are the subject of the module's first two lessons: `GOMEMLIMIT` in [memory and the garbage collector](/learn/go/performance-and-production/memory-and-the-garbage-collector), `GOMAXPROCS` in [the scheduler in production](/learn/go/performance-and-production/the-scheduler-in-production).

## `go:embed`: the files travel inside the binary

The opening program read `static/index.html` from its working directory, so it worked from one directory only, and the image had to ship the source tree. `//go:embed` (Go 1.16) compiles the files into the program:

```go fragment
//go:embed static
var staticFiles embed.FS
```

The directive sits directly above a package-level `string`, `[]byte` or `embed.FS`, with patterns relative to the package directory. Since Go 1.22 the standard library serves an `fs.FS` directly:

```go
	assets, err := fs.Sub(staticFiles, "static") // serve static/index.html as /index.html
	if err != nil {
		return nil, err
	}
	mux := http.NewServeMux()
	mux.Handle("GET /", http.FileServerFS(assets)) // Go 1.22
```

```text
$ curl -s localhost:47080/
<!doctype html><title>shipdemo</title><h1>Hello from an embedded file</h1>
```

The same mechanism carries templates (`template.ParseFS`), SQL migrations (goose and golang-migrate accept an `fs.FS`) and default configuration. The `embed` documentation sets the limits: no files outside the module (no `../`, no `.git`, no symbolic links, no other module's directory); names starting with `.` or `_` are skipped when a pattern names a directory, unless it is written `all:static`; every pattern must match something, so a missing directory is a compile error, not a 404 in production; and only package-level variables qualify.

The binary grows by the files, held in memory for the process's life: right for kilobytes of templates, wrong for gigabytes of media. Editing a template means rebuilding; for a fast edit loop, a development flag swaps in `os.DirFS("static")`, which works because both are an `fs.FS`. In return, assets cannot go missing in production and are versioned with the code that uses them.

This platform makes the same choice in Rust. Its first architecture decision, `docs/adr/0001-rust-monolith-with-embedded-content.md`, ships one binary with the single-page app and the curriculum compiled in:

```text repo:docs/adr/0001-rust-monolith-with-embedded-content.md
- A content change is a deploy (about a minute with cached dependency layers). Acceptable.
- The binary is self-contained and the image is small; there is no "content missing in prod" failure mode.
```

Rust needs a detail Go does not. Cargo cannot see which files the `include_dir!` macro read, so the crate has a build script to tell it:

```rust repo:crates/api/build.rs
fn main() {
    println!("cargo:rerun-if-changed=../../web/dist");
    println!("cargo:rerun-if-env-changed=ASCEND_BUILD_ID");
}
```

`go:embed` is part of the toolchain, so the go command puts embedded files' contents in the build cache key: editing one rebuilds the package with nothing to configure.

## Supply chain, PGO and `GOAMD64`

Because the binary lists every module version, it can be audited after the build: `govulncheck -mode=binary ./shipdemo` checks it against the Go vulnerability database (`No vulnerabilities found.` here); source mode, which reports only vulnerable functions your code reaches, belongs to [vet, staticcheck and CI](/learn/go/testing-and-tooling/vet-staticcheck-and-ci). The same list feeds a software bill of materials (Syft, `cyclonedx-gomod`), and Sigstore's `cosign` signs the image and can attach the SBOM as an attestation. ko (images for Go programs without a Dockerfile) and GoReleaser (cross-compiled archives, checksums, SBOMs and signatures from one configuration) package these steps.

Profile-guided optimisation is a build input too. Go 1.21's release notes made it generally available: a CPU profile named `default.pgo` in the main package's directory makes `go build` inline and devirtualise the hot paths it shows, and Michael Pratt's ["Profile-guided optimization in Go 1.21"](https://go.dev/blog/pgo) (2023) reports typical CPU gains of 2 to 7 percent. Take the profile from production, commit it (the post recommends this, and it keeps builds reproducible), and refresh it now and then; [fuzzing, benchmarks and profiling](/learn/go/testing-and-tooling/fuzzing-benchmarks-and-profiling) shows how to capture one. Finally, `GOAMD64` (Go 1.18) sets the minimum x86-64 level, from `v1` (the default, runs anywhere) to `v3` (AVX2-era servers), trading newer instructions for refusing to start on older machines.

## What the community settled on, and where it still argues

Settled: `CGO_ENABLED=0` unless a dependency needs C, multi-stage builds, a non-root user, `-trimpath`, versions read from the binary, and small assets embedded.

Still argued:

- **`scratch`, distroless or Alpine.** Distroless adds certificates, zone data and a non-root user in 5.8 MB, without a shell or package manager; `scratch` makes you add those by hand; Alpine adds a shell and `apk`, and more for scanners to report. This course's position: distroless `static:nonroot` for production, `scratch` when you want every byte accounted for, and ephemeral debug containers instead of a shell in every image.
- **`-s -w` or not.** Most teams strip release binaries; teams that debug production with Delve keep symbols, or strip and archive the unstripped build. Strip, and archive if anyone debugs production.
- **`ReadBuildInfo` or `-X`.** Since Go 1.24 stamps the module version from tags, `ReadBuildInfo` covers what most services used `-X` for. Use `-X` only for what the build cannot see.

## When to break the rule

- **A dependency needs cgo**: SQLite through `mattn/go-sqlite3`, librdkafka through `confluent-kafka-go`, a vendor SDK. Build with cgo, ship on a glibc base (`distroless/cc`, Debian slim), and cross-compile with a real C toolchain or on the target architecture. Check first for a pure Go alternative (`modernc.org/sqlite`, `segmentio/kafka-go`); it gives back static binaries and free cross-compilation.
- **The image is a toolbox, not a service**: a job that runs shell scripts, a CI image, a debugging image. A shell and a package manager are the point; use Alpine or Debian slim.
- **Large or independently deployed assets**: media, datasets, a front end on its own release schedule. Serve them from object storage or a CDN.

## How it fails in production

**The container exits at once with `exec /app: no such file or directory`.** Symptom: the file is plainly in the image, and nothing is printed. Diagnosis: `file` says `dynamically linked, interpreter /lib64/ld-linux-x86-64.so.2`: built with cgo on in the `golang` image, copied to `scratch` or Alpine. Fix: `CGO_ENABLED=0`, and a CI step that fails unless `go version -m` on the artifact shows it.

**HTTPS or time-zone conversion fails only in production.** Symptom: `x509: certificate signed by unknown authority` on every call to a provider, or `unknown time zone America/New_York` in a report, while tests pass. Diagnosis: the runtime image lacks CA certificates or zone data that every laptop has. Fix: distroless, or the certificate file and `-tags timetzdata`, plus a smoke test that runs the real image and makes one HTTPS call and one `LoadLocation`.

**Every image reports `+dirty`, or `(devel)`.** Symptom: `/version` says `v0.3.3+dirty` for a clean release commit, or `(devel)` everywhere. Diagnosis: for `+dirty`, `.dockerignore` excludes a tracked file (measured: excluding `README.md` was enough; `git status` in the build stage showed ` D README.md`); for `(devel)`, no `.git` in the context, or no `git` in the build image with `-buildvcs` left on `auto`. Fix: exclude only untracked files, or exclude `.git` on purpose and pass the revision with `-X`; build releases with `-buildvcs=true`.

**Deploys drop requests, or hang until SIGKILL.** Symptom: 502s at every rollout, or pods `Terminating` for the whole grace period. Diagnosis: a program with no SIGTERM handling exits at once; an entrypoint script without `exec` means the program never receives SIGTERM. Fix: handle SIGTERM in `run`; exec-form `ENTRYPOINT`.

## What a reviewer flags

- **A single-stage Dockerfile on the `golang` image.** Fix: a build stage and a distroless or `scratch` runtime stage.
- **`go build` without `CGO_ENABLED=0` in a service's image.** Fix: set it, or justify cgo and ship on a glibc base.
- **`COPY . .` before `go mod download`.** Fix: copy `go.mod` and `go.sum` first so the module layer survives code changes.
- **No `USER` in the runtime stage.** Fix: `USER 65532:65532` or the `nonroot` tag.
- **A `/version` fed from an environment variable.** Fix: `debug.ReadBuildInfo`, with `-X` only for what the build cannot see.
- **`-ldflags -X` with a name that is not exactly `importpath.variable`.** Fix: check the stamped value in CI, since the linker ignores a mismatch.
- **Files read relative to the working directory.** Fix: `go:embed` for assets that ship with the code, or an explicit, configured path.
- **A shell-form or script entrypoint without `exec`.** Fix: exec form, so the binary is PID 1 and gets SIGTERM.
- **A new build tag with no CI job that builds it.** Fix: build every tag combination you ship, or do not add the tag.

## Try it locally

None of this fits a single-file exercise: tags need several files, `file` and cross-compilation a real toolchain, images Docker. Make a module with `static/index.html`, the version handler above and a `main` that serves both on `:8080` (`http.FileServerFS` over the embedded directory), add this lesson's Dockerfile and `bin/` to `.gitignore`, commit, tag `v0.1.0`, then:

```bash
go build -o bin/app . && file bin/app && ldd bin/app
CGO_ENABLED=0 go build -o bin/app . && file bin/app && ldd bin/app
for t in linux/arm64 darwin/arm64 windows/amd64; do
  CGO_ENABLED=0 GOOS=${t%/*} GOARCH=${t#*/} go build -trimpath -ldflags="-s -w" -o bin/app-${t%/*}-${t#*/} .
done; ls -l bin/ && file bin/app-*
go version -m bin/app
CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o bin/small . && ls -l bin/app bin/small
docker build -t app:dev . && docker history app:dev && docker run --rm -p 127.0.0.1:8080:8080 app:dev
```

You should see what this lesson measured: `dynamically linked`, then `statically linked` and `not a dynamic executable` (on Linux with `gcc` installed); Mach-O and PE32+ files from the loop; a `mod` line of `v0.1.0`, with `+dirty` once you edit a file without committing; a stripped binary about a third smaller; and an image of a few megabytes whose `/version` reports your commit. `docker stop` ends its log with your shutdown message. Remove the image afterwards (`docker rmi app:dev`).

## Exercise

The sandbox runs a test binary, which has build information but no VCS settings, so the exercise is the part of version stamping that can be tested there: reading build information of every shape, including none.

```exercise
id: version-from-build-info
title: "Fix it: a version endpoint that panics on a development build"
prompt: |
  `FromBuildInfo` turns what `debug.ReadBuildInfo` returns into the `Build`
  that a service's `/version` endpoint serves and logs at start-up. It was
  written against a release binary, and it trusts everything: it ignores
  `ok`, reports a development build's `(devel)` as its version, and its
  `String` method slices the revision to 12 characters. On a binary built
  without a repository (a Docker context without `.git`), in a test, or with
  no build information at all, it either reports nonsense or panics.

  Make it defensive without changing what it reports for a release build:
  no build information gives version `devel`, revision `unknown` and the
  running toolchain's version; a main-module version of `(devel)` (or empty)
  becomes `devel`; a missing revision is `unknown`; and `String` shortens the
  revision to at most 12 characters without slicing past its end.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import "runtime/debug"

    // Build describes the running binary: the /version endpoint returns it and
    // the service logs it once at start-up.
    type Build struct {
    	Version  string // the main module's version: "v1.4.2", a pseudo-version, or "devel"
    	Revision string // the full VCS commit hash, or "unknown"
    	Time     string // the commit time as stamped (RFC 3339), or ""
    	Modified bool   // built from a working tree with uncommitted changes
    	Go       string // the toolchain that built it, such as "go1.27.5"
    }

    // FromBuildInfo turns what debug.ReadBuildInfo returned into a Build.
    func FromBuildInfo(info *debug.BuildInfo, ok bool) Build {
    	b := Build{Version: info.Main.Version, Go: info.GoVersion}
    	for _, s := range info.Settings {
    		switch s.Key {
    		case "vcs.revision":
    			b.Revision = s.Value
    		case "vcs.time":
    			b.Time = s.Value
    		case "vcs.modified":
    			b.Modified = s.Value == "true"
    		}
    	}
    	return b
    }

    // Current describes the running binary.
    func Current() Build {
    	return FromBuildInfo(debug.ReadBuildInfo())
    }

    // String formats a Build for a log line: "v1.4.2 (3f2a9c1d0e4b, modified) go1.27.5",
    // with the revision shortened to at most 12 characters.
    func (b Build) String() string {
    	s := b.Version + " (" + b.Revision[:12]
    	if b.Modified {
    		s += ", modified"
    	}
    	return s + ") " + b.Go
    }
test_file:
  go: |
    package exercise

    import (
    	"runtime"
    	"runtime/debug"
    	"testing"
    )

    // stamped builds the *debug.BuildInfo that go build embeds for a module at
    // version, with the given VCS settings (key, value, key, value, ...).
    func stamped(version string, vcs ...string) *debug.BuildInfo {
    	info := &debug.BuildInfo{GoVersion: "go1.27.5", Path: "example.com/shop/cmd/api"}
    	info.Main = debug.Module{Path: "example.com/shop", Version: version}
    	info.Settings = []debug.BuildSetting{{Key: "CGO_ENABLED", Value: "0"}, {Key: "GOOS", Value: "linux"}}
    	for i := 0; i+1 < len(vcs); i += 2 {
    		info.Settings = append(info.Settings, debug.BuildSetting{Key: vcs[i], Value: vcs[i+1]})
    	}
    	return info
    }

    const rev = "3f2a9c1d0e4b5a6978877665544332211aabbccd"

    func TestDescribesAReleaseBuild(t *testing.T) {
    	info := stamped("v1.4.2", "vcs", "git", "vcs.revision", rev, "vcs.time", "2026-12-01T10:00:00Z", "vcs.modified", "false")
    	got := FromBuildInfo(info, true)
    	want := Build{Version: "v1.4.2", Revision: rev, Time: "2026-12-01T10:00:00Z", Go: "go1.27.5"}
    	if got != want {
    		t.Errorf("FromBuildInfo = %#v, want %#v", got, want)
    	}
    	if s, want := got.String(), "v1.4.2 (3f2a9c1d0e4b) go1.27.5"; s != want {
    		t.Errorf("String() = %q, want %q", s, want)
    	}
    }

    func TestReportsAModifiedWorkingTree(t *testing.T) {
    	info := stamped("v1.4.3-0.20261201100000-3f2a9c1d0e4b+dirty", "vcs", "git", "vcs.revision", rev, "vcs.modified", "true")
    	got := FromBuildInfo(info, true)
    	if !got.Modified {
    		t.Errorf("FromBuildInfo(...).Modified = false, want true (vcs.modified is %q)", "true")
    	}
    	if s, want := got.String(), "v1.4.3-0.20261201100000-3f2a9c1d0e4b+dirty (3f2a9c1d0e4b, modified) go1.27.5"; s != want {
    		t.Errorf("String() = %q, want %q", s, want)
    	}
    }

    func TestReportsADevelBuildAsDevel(t *testing.T) {
    	info := stamped("(devel)", "vcs", "git", "vcs.revision", rev, "vcs.modified", "false")
    	if got := FromBuildInfo(info, true).Version; got != "devel" {
    		t.Errorf("Version for a module stamped %q = %q, want %q", "(devel)", got, "devel")
    	}
    }

    func TestHandlesABuildWithoutVCSInformation(t *testing.T) {
    	// What a Docker build stamps when .git is not in the build context.
    	got := FromBuildInfo(stamped("(devel)"), true)
    	want := Build{Version: "devel", Revision: "unknown", Go: "go1.27.5"}
    	if got != want {
    		t.Errorf("FromBuildInfo = %#v, want %#v", got, want)
    	}
    	if s, want := got.String(), "devel (unknown) go1.27.5"; s != want {
    		t.Errorf("String() = %q, want %q", s, want)
    	}
    }

    func TestHandlesNoBuildInformationAtAll(t *testing.T) {
    	// What debug.ReadBuildInfo returns in a binary built without module support.
    	got := FromBuildInfo(nil, false)
    	want := Build{Version: "devel", Revision: "unknown", Go: runtime.Version()}
    	if got != want {
    		t.Errorf("FromBuildInfo(nil, false) = %#v, want %#v", got, want)
    	}
    }

    func TestKeepsAShortRevisionWhole(t *testing.T) {
    	info := stamped("v0.9.0", "vcs", "hg", "vcs.revision", "a1b2c3", "vcs.modified", "false")
    	if s, want := FromBuildInfo(info, true).String(), "v0.9.0 (a1b2c3) go1.27.5"; s != want {
    		t.Errorf("String() = %q, want %q", s, want)
    	}
    }

    func TestCurrentDescribesThisTestBinary(t *testing.T) {
    	// go test does not stamp VCS information, and a test binary's main module is "(devel)".
    	got := Current()
    	if got.Go != runtime.Version() || got.Version != "devel" {
    		t.Errorf("Current() = %#v, want Version %q and Go %q", got, "devel", runtime.Version())
    	}
    }
hints:
  - "Start with defaults that are true of every binary (`devel`, `unknown`, `runtime.Version()`), return them when there is nothing to read, and let the build information overwrite them."
  - "`ok` is the contract: when it is false, `info` may be nil. Check it before touching a field."
  - "Slicing past the end of a string panics. Shorten only when the revision is longer than 12 characters."
```

## Senior signals

- You check an artifact rather than the build script: `file`, `ldd` and `go version -m` say whether it is static, which flags built it, which commit it is, and every dependency version.
- You build services with `CGO_ENABLED=0` and can say which standard packages would otherwise pull in libc, and what it costs to cross-compile once cgo is in.
- Your `/version` comes from `debug.ReadBuildInfo`, you know what Go 1.24 changed about the main module's version, and you know the three cases where `-ldflags -X` is still needed and that the linker ignores a misspelled name.
- You can account for a binary's size: code, the pclntab the runtime needs, and the DWARF and symbols that `-s -w` removes, and you know that tracebacks and profiles survive stripping.
- Your images are multi-stage, non-root and a few megabytes, and you know what `scratch` lacks (CA certificates, zone data, a user, a shell) and how each is added back.
- You know the binary is PID 1, that Go exits on SIGTERM unless it handles it, and that a shell entrypoint without `exec` turns every deploy into a SIGKILL.
- You embed assets, templates and migrations with `go:embed` when they are small and versioned with the code, and you can say what it costs.

## Check yourself

```quiz
- q: >-
    A service imports only the standard library (`net/http`, `database/sql` with a pure Go driver, `os/user`). It is built with `go build` in the `golang:1.27.5` image and the binary is copied into `FROM scratch`. What happens when the container starts?
  options: ["The build fails, because `os/user` needs cgo on Linux", "It fails with `exec /app: no such file or directory`", "It runs, but DNS lookups fail because scratch has no resolver", "It runs, because Go binaries are always statically linked"]
  answer: 1
  explanation: >-
    The golang image has gcc, so cgo is enabled, and net and os/user use their libc implementations: the binary is dynamically linked against glibc with the interpreter /lib64/ld-linux-x86-64.so.2. scratch has no such file, and the kernel reports the missing interpreter as the binary not being found. Building with CGO_ENABLED=0 (or the netgo and osusergo tags) makes it static. Static linking is the default only when cgo is off, and the build itself succeeds either way.
- q: |-
    What does this print when built with `go build -ldflags "-X main.Version=v2.0.0"`?

    ```go
    package main

    import "fmt"

    var version = "dev"

    func main() {
    	fmt.Println(version)
    }
    ```
  options: ["`dev`, because -X cannot change a variable with an initialiser", "`dev`, because the linker ignores a name that does not match", "`v2.0.0`, because -X matches names case-insensitively", "Nothing: the link fails, since main.Version does not exist"]
  answer: 1
  explanation: >-
    -X sets a package-level string variable by its exact name, and a name that matches nothing is ignored without a warning, so version keeps "dev". The variable is called version, not Version. An initialiser to a constant string does not stop -X; measured, -X main.version=v1.2.3 printed v1.2.3 for the same program. Check the stamped value in CI rather than trusting the flag.
- q: >-
    Images built in CI report a version ending in `+dirty` for commits that are clean in the repository. The Dockerfile copies the whole context, including `.git`, and builds with the default `-buildvcs`. What is the most likely cause?
  options: ["The build cache mount keeps a stale version", "The `.dockerignore` excludes a file that Git tracks", "`-trimpath` marks every build as modified", "`go mod download` rewrites go.sum in the image"]
  answer: 1
  explanation: >-
    Inside the build stage Git compares the copied tree with the commit; a tracked file left out by .dockerignore looks deleted, so vcs.modified is true and Go 1.24+ appends +dirty to the version. Measured: excluding README.md was enough, and git status in the build stage showed it as deleted. -trimpath only rewrites recorded paths, the build cache does not change stamping, and build commands do not modify go.sum by default since Go 1.16.
- q: |-
    A reviewer reads this Dockerfile for a Go HTTP service. Which comment matters most?

    ```dockerfile
    FROM golang:1.27.5 AS build
    WORKDIR /src
    COPY . .
    RUN go mod download
    RUN CGO_ENABLED=0 go build -o /app .

    FROM scratch
    COPY --from=build /app /app
    ENTRYPOINT ["/app"]
    ```
  options: ["Copy go.mod and go.sum before the rest, so modules are cached", "Add `-ldflags=\"-s -w\"` to shrink the binary by a third", "Use alpine instead of scratch so the image has a shell", "scratch has no CA certificates, zone data or non-root user"]
  answer: 3
  explanation: >-
    The others are improvements; this one is a production failure. With no CA certificates every outbound HTTPS call fails with x509: certificate signed by unknown authority, LoadLocation fails without zone data, and the process runs as root. Copy ca-certificates.crt, build with -tags timetzdata, add USER 65532:65532, or use distroless static nonroot, which has all three. Layer order is build speed, stripping is size, and a shell in the image is a debugging convenience with a security cost.
- q: >-
    A Go service runs as PID 1 in a container and never calls `signal.Notify` or `signal.NotifyContext`. What happens when the orchestrator sends SIGTERM during a request?
  options: ["It panics with a stack trace of every goroutine", "It exits at once with status 143 and drops the request", "It finishes in-flight requests, then exits with status 0", "Nothing: PID 1 ignores SIGTERM, so it is killed after the grace period"]
  answer: 1
  explanation: >-
    The Go runtime installs its own signal handlers, and by default SIGTERM makes the program exit, PID 1 or not; measured, docker stop ended it at once with status 143. Ignoring SIGTERM as PID 1 is what happens to programs that rely on the kernel's default action, such as a shell running the binary as a child, which here waited the full grace period and was killed with SIGKILL. Draining needs NotifyContext and Shutdown; a stack dump is SIGQUIT's behaviour.
```
