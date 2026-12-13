---
slug: packages-and-naming
title: "Packages and naming: design for the call site"
description: Go packages as the unit of naming, visibility, compilation and API; names that read well with their package prefix; internal/ and what the toolchain enforces; project layout versus folklore; import cycles and the three fixes; init and package-level state; modules, minimal version selection and the /v2 rule; doc comments as part of the API.
minutes: 55
difficulty: medium
tags: [go, golang, packages, naming, internal, project-layout, import-cycles, modules, mvs, doc-comments]
---
A Python service grows the way Python services do. Models in one module, business logic in another, and a `utils.py` that collects whatever has no obvious home:

```python
# shop/models.py
class Order:
    def total(self):
        from shop.services import discount  # imported here, or the cycle breaks start-up
        return self.cents - discount(self)

# shop/services.py
from shop.models import Order

def discount(order: Order) -> int:
    return order.cents // 10
```

The function-level import is a known Python trick: `models` and `services` import each other, and moving one import into a function body makes the cycle survivable. Ported to Go in the first month, the layout survives intact, as packages `models`, `services` and `utils`, and the first `go build` ends the experiment:

```go fragment
// models/order.go
package models

import "example.com/shop/services"

func (o Order) Total() int64 { return o.Cents - services.Discount(o) }

// services/pricing.go
package services

import "example.com/shop/models"

func Discount(o models.Order) int64 { return o.Cents / 10 }
```

```text
$ go build ./...
package example.com/shop/models
	imports example.com/shop/services from order.go
	imports example.com/shop/models from pricing.go: import cycle not allowed
```

There is no function-level import to reach for. And the `utils` package that compiled fine draws its own review comments:

```go
// utils has helpers that are used all over the service.
package utils

import (
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
)

const DEFAULT_CURRENCY = "EUR"

// formats an amount of money for display
type UtilsMoneyFormatter struct {
	Currency string
}

func (self UtilsMoneyFormatter) FormatMoney(cents int64) string {
	return fmt.Sprintf("%s %d.%02d", self.Currency, cents/100, cents%100)
}

func GetEnvOrDefault(key string, default_value string) string {
	if v, ok := os.LookupEnv(key); ok {
		return v
	}
	return default_value
}

func ParseUserId(raw string) (int, error) {
	id, err := strconv.Atoi(strings.TrimSpace(raw))
	if err != nil || id <= 0 {
		return 0, errors.New("Invalid user id.")
	}
	return id, nil
}
```

Staticcheck (2026.2.2) with its style checks enabled finds eight things:

```text
$ staticcheck -checks inherit,ST1000,ST1003,ST1016,ST1020,ST1021,ST1022 ./...
utils.go:1:1: package comment should be of the form "Package utils..." (ST1000)
utils.go:12:7: should not use ALL_CAPS in Go names; use CamelCase instead (ST1003)
utils.go:14:1: comment on exported type UtilsMoneyFormatter should be of the form "UtilsMoneyFormatter ..." (with optional leading article) (ST1021)
utils.go:19:7: receiver name should be a reflection of its identity; don't use generic names such as "this" or "self" (ST1006)
utils.go:23:34: should not use underscores in Go names; func parameter default_value should be defaultValue (ST1003)
utils.go:30:6: func ParseUserId should be ParseUserID (ST1003)
utils.go:33:13: error strings should not be capitalized (ST1005)
utils.go:33:13: error strings should not end with punctuation or newlines (ST1005)
```

A reviewer adds the four a linter cannot see: the package name says nothing, callers will write `utils.UtilsMoneyFormatter`, `GetEnvOrDefault` has a `Get` it does not need, and the three functions have nothing in common except that nobody knew where to put them. This lesson is about the unit all of those comments are really about: the package. It assumes the [previous lesson's](/learn/go/the-go-way/composition-over-inheritance) accessor naming and the [interface lesson's](/learn/go/the-go-way/methods-and-interfaces) rule that interfaces belong to their consumer, and it connects to the platform's lesson on [architecture and boundaries](/learn/senior-craft/software-craft/architecture-and-boundaries).

## A package is four things at once

A Python module is a namespace you can import in pieces (`from x import y`), and privacy is a leading underscore that nothing enforces. A Go package is more than that, and every design rule in this lesson follows from its four roles:

1. **The unit of naming.** Outside the package, every exported identifier is written with the package name in front: `bytes.Buffer`, `http.Server`. There is no `from bytes import Buffer`. So a name is designed as a pair: package plus identifier.
2. **The unit of visibility.** The Go specification's "Exported identifiers" rule is mechanical: an identifier is exported if its first character is an upper-case letter and it is declared at package level (or is a field or method name). Everything else is visible to every file in the package and to nothing outside it. There is no file privacy and no `protected`; without inheritance there is no subclass to protect anything for.
3. **The unit of compilation.** The compiler builds one package at a time, after its dependencies, reading their compiled export data instead of their source. That needs the imports to form a directed acyclic graph, and the specification's "Import declarations" section makes it a rule: "It is illegal for a package to import itself, directly or indirectly." The section on package initialization depends on it too: imported packages are initialized before the package that imports them, an order that a cycle would make impossible to define.
4. **The unit of API.** `go doc`, pkg.go.dev and semantic versioning all work per package. What a package exports is what you have promised.

The cycle rule is the one Python engineers feel first, and it is a feature. Python's import graph can be anything, so an architecture rule like "the domain does not depend on the web layer" holds only as long as everyone remembers it. Go's import graph is checked on every build. The platform's own architecture lesson makes the same point about its Rust crates: the build graph is the cheapest fitness function there is.

## Name the package for what it provides

Go Code Review Comments, "Package Names", says to avoid meaningless names "like util, common, misc, api, types, and interfaces". Google's style decisions, "Package names", list util, utility, common, helper, model and testhelper as uninformative names "that would tempt users of the package to rename it when importing". The Go blog's "Package names" (Sameer Ajmani, 2015) gives the mechanism under "Bad package names": such a package tells clients nothing about what it contains, is hard to keep focused, accumulates dependencies "that can make compilation significantly and unnecessarily slower", and collides with other generic names in client code. Its fix, "Break up generic packages", is to pull types and functions with common name elements into their own package.

Dissolving `utils` shows how little was holding it together:

| Before | After | Why |
|---|---|---|
| `utils.UtilsMoneyFormatter{Currency: "EUR"}.FormatMoney(c)` | `money.Amount{Cents: c, Currency: "EUR"}.String()` | A `money` package with a type that knows how to print itself |
| `utils.GetEnvOrDefault("PORT", "8080")` | `cmp.Or(os.Getenv("PORT"), "8080")` | The standard library already does it (`cmp.Or`, Go 1.22); a one-line helper is not worth a dependency |
| `utils.ParseUserId(raw)` | `user.ParseID(raw)` | It belongs with the type it produces |

The same reasoning rules out packages by kind, which is what `models`, `services`, `controllers`, `handlers` and `types` are. A package named for a layer has nothing in common except its role, so every feature cuts across all of them, and as soon as one layer needs something from another in both directions you have the cycle from the opening. Package by what the code is about: `order`, `pricing`, `money`, `postgres`, `httpapi`.

The rules for the name itself are short, and the blog post, Code Review Comments and Google's decisions agree on them: lower case, one word, no underscores or `mixedCaps` (`tabwriter`, not `tabWriter`), short because it is typed at every call site, singular (`net/url`, not `urls`), and not a name a caller will want for a local variable (Google's example: `usercount` is a better package name than `count`).

## Names read from the call site

Because the package name is always in front, an exported name is designed for how it reads after the dot.

**No stutter.** Code Review Comments' example: in package `chubby` the type is `File`, written `chubby.File`, not `ChubbyFile`. The blog's example: the HTTP server is `http.Server`, not `http.HTTPServer`. Google's "Repetition" gives `widget.NewWidget -> widget.New` and `db.LoadFromDatabase -> db.Load`. The standard library has a few deliberate exceptions where the type is the whole point of the package (`context.Context`, `time.Time`); they are accepted because nothing shorter would be clearer, not because stutter is fine.

**`New` or `NewX`.** If a package provides one main type, its constructor is `New` (`list.New`, `ring.New`). If it provides several, each gets `NewX` (`bufio.NewReader`, `bufio.NewWriter`). `go doc` groups a constructor under the type it returns, as this lesson's `money` package shows:

```text
$ go doc
package money // import "example.com/shop/money"

Package money represents amounts of money as integer minor units (cents) in a
named currency, and parses and formats them.

var ErrCurrencyMismatch = errors.New("money: currency mismatch")
type Amount struct{ ... }
    func Parse(s string) (Amount, error)
type ParseError struct{ ... }
```

**Errors.** A sentinel error is a variable named `ErrX`, and staticcheck's ST1012 (on by default) enforces it. An error type is named `XError` and usually used as a pointer, like `*fs.PathError`. Error strings start in lower case and have no trailing punctuation, because they are composed into longer messages (Code Review Comments, "Error Strings"; ST1005). A package prefix in the string (`"money: ..."`) tells a reader of a log line where it came from:

```go
// ErrCurrencyMismatch is returned when amounts in different currencies are combined.
var ErrCurrencyMismatch = errors.New("money: currency mismatch")

// A ParseError reports a string that is not an amount.
type ParseError struct {
	Input string
	Err   error // the underlying cause, if any
}
```

At the call site those read as `errors.Is(err, money.ErrCurrencyMismatch)` and `var pe *money.ParseError`: no word is wasted, and none is missing.

**Initialisms and `MixedCaps`.** `ServeHTTP`, `userID`, `ParseURL`: an initialism keeps one case throughout (Code Review Comments, "Initialisms"; ST1003). Constants are `MixedCaps` too: `maxLength`, never `MAX_LENGTH` (Code Review Comments, "Mixed Caps").

**Receivers.** One or two letters, an abbreviation of the type, the same in every method, never `self` or `this` (Code Review Comments, "Receiver Names"; Google's "Receiver names"; ST1006 for `self`, ST1016 for inconsistency).

**When a long name is right.** Code Review Comments, "Variable Names", states the rule as distance: the further from its declaration a name is used, the more descriptive it must be. A loop index is `i`; a package-level variable or an exported function used across a codebase gets the words it needs: `http.DefaultMaxHeaderBytes`, `tls.Config.InsecureSkipVerify`. Short is a consequence of narrow scope, not a style.

## `internal/`: a boundary the toolchain enforces

Visibility by capital letter stops at the package. Exported means exported to the world, including packages you only meant to share between two directories of your own module. The `go` command adds one more level. Its documentation (`go help importpath`, "Internal packages") says that code in or below a directory named `internal` is importable only by code in the tree rooted at the parent of `internal`. Try it from another module:

```text
$ go build .
package example.com/app
	main.go:3:8: use of internal package example.com/shop/internal/ledger not allowed
```

That is how a module keeps its public surface small while still splitting its implementation into packages: anything under `internal/` can change in any release, because nothing outside the module can have imported it. The Go team's "Organizing a Go module" page (go.dev/doc/modules/layout) recommends it in so many words: "It's recommended to keep packages in `internal` as much as possible." For a server, which nobody imports, it suggests keeping the packages that implement the server's logic in `internal` as well.

## Laying out a module

The same page describes layouts from a single package in the module root up to a repository with several commands and libraries, and it is short. The rules a senior engineer applies:

- **Start flat.** A small service is `go.mod`, `main.go` and a handful of files in one package. That is not unfinished; it is the right shape until something has a reason to be separate.
- **Split when a package has a reason to exist**: a concept with its own vocabulary and invariants (`money`), a dependency you want to isolate (`postgres`, so only one package imports the driver), or code another binary will share. Google's best practices, "Package size", give a test: if a user of two packages must import both to use either meaningfully, they are one package.
- **Commands go in `cmd/<binary>/main.go`** once a repository has more than one, or has libraries beside its commands. Each `main` stays small and wires things together; the logic lives in importable packages.
- **No `pkg/` by reflex, no package per type, no packages per layer.**

That last rule needs a note on folklore. `golang-standards/project-layout` is a popular GitHub repository with `cmd/`, `pkg/`, `internal/`, `api/`, `configs/` and many more top-level directories. Despite the organisation's name, its own README says it is "NOT an official standard defined by the core Go dev team". In April 2021 Russ Cox, then the Go tech lead, opened an issue on it titled "this is not a standard Go project layout", observing that "the vast majority of packages in the Go ecosystem do not put the importable packages in a pkg subdirectory" and that what it describes "is just very complex, and Go repos tend to be much simpler". The Go team's own page does not mention `pkg/` at all. A `pkg/` directory adds four characters to every import path and no protection: everything in it is importable, which is what `internal/` exists to prevent.

## Import cycles: the three fixes

The cycle error names the edge that closed the loop (`imports example.com/shop/models from pricing.go`). There are three standard fixes, in the order to try them.

**1. Define the interface at the consumer.** `models` needed a discount from `services`, and `services` needed `Order` from `models`. Invert the first edge: the package that needs a behaviour declares the interface it needs, and the other package implements it.

```go
// Package order is the shop's domain: what an order is and what it costs.
// It imports nothing from the rest of the service.
package order

// An Order is a customer's purchase.
type Order struct {
	Customer string
	Cents    int64
}

// A DiscountPolicy decides how much to take off an order. Package order
// declares what it needs; package pricing provides it.
type DiscountPolicy interface {
	Discount(o Order) int64
}

// Total returns the order's price after the policy's discount.
func (o Order) Total(p DiscountPolicy) int64 {
	return o.Cents - p.Discount(o)
}
```

Package `pricing` imports `order` and provides a type with a `Discount(order.Order) int64` method; `order` imports nothing; `main` passes one to the other. That is dependency inversion, the same move the [architecture lesson](/learn/senior-craft/software-craft/architecture-and-boundaries) makes with ports, and it is why Go's "interfaces belong to the consumer" rule and its cycle rule reinforce each other.

**2. Move the shared type down.** When two packages both need a type and neither owns it, put it in a lower package they both import. The trap is to call that package `types` or `common` and keep feeding it; name it for the concept (`order`), and keep behaviour that depends on other packages out of it.

**3. Merge the packages.** If two packages call each other in both directions, they are probably one package that was split by layer or by file size. Go's packages can be large: `net/http` keeps its client, server and cookies in one package with files `client.go`, `server.go` and `cookie.go`.

The direction rule behind all three: dependencies point inward. The domain (`order`, `money`) is at the centre and imports nothing from the service. Storage (`postgres`) and transport (`httpapi`) are at the edges and import the domain. `main` is outermost and imports everything to wire it together. A cycle is almost always an edge pointing outward.

## `init` and package-level state

An `init` function runs when its package is initialized, before `main`, in an order determined by the import graph, and it cannot return an error. Package-level variables are shared by everything in the process. Python engineers bring both from module-level code, and reviewers push back on both, for reasons Google's best practices, "Global state", list: two parts of a program that never mention each other interact through the shared state; tests that should be independent depend on which ran first; a test cannot substitute a fake without mutating the global; and callers must know whether it is safe to call an API before `init` has run or flags are parsed. Uber's guide (one company's conventions) says to avoid `init` where possible, and that what an `init` cannot do deterministically, without I/O or environment, belongs in `main`.

The standard library has a cautionary example. Importing `net/http/pprof` registers its handlers on `http.DefaultServeMux` in an `init` function. A service whose public server uses the default mux serves profiling data, including the process's command line, to the world:

```go
	// The public API registers its routes on the default mux and serves it.
	http.HandleFunc("GET /orders", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprintln(w, "[]")
	})
	for _, path := range []string{"/orders", "/debug/pprof/cmdline", "/debug/pprof/goroutine?debug=1"} {
		rec := httptest.NewRecorder()
		http.DefaultServeMux.ServeHTTP(rec, httptest.NewRequest("GET", path, nil))
		fmt.Println(rec.Code, path)
	}
```

```text
200 /orders
200 /debug/pprof/cmdline
200 /debug/pprof/goroutine?debug=1
```

Nobody in the API's code imported `pprof`; a blank import three packages away did. What replaces the pattern is explicit construction: state lives in a value made by a constructor (`http.NewServeMux()`, `NewStore(db)`), dependencies are passed in, and `main` wires the program together (the services module's lesson on structure and dependency injection develops the `main` side). Google's litmus tests also say when global state is acceptable: when it is logically constant (a sentinel error, a `regexp.MustCompile` table), or when callers cannot observe it (a private cache whose hits and misses look the same). For a lazily computed constant, `sync.OnceValue` (Go 1.21) replaces the `init`. Registration through a blank import (`database/sql` drivers, `image/png` decoders) remains the one widely accepted use of `init`.

## Modules: what a senior engineer must know

A module is a tree of packages versioned together, described by `go.mod` at its root: the module path (which prefixes every import path in it), a `go` line (since Go 1.21, a hard minimum: an older toolchain will not build the module), and `require` lines naming the minimum version of each dependency.

**The `/v2` rule.** The Go modules reference, "Major version suffixes", states the import compatibility rule: if an old package and a new package have the same import path, the new package must be backwards compatible with the old one. So a breaking release changes the import path: starting with v2, the module path must end in `/v2`. Tag `v2.0.0` on a module whose `go.mod` still says `module example.com/d`, and the `go` command refuses it:

```text
$ go get example.com/d@v2.0.0
go: downloading example.com/d v2.0.0
go: unzip …/example.com/d/@v/v2.0.0.zip: example.com/d@v2.0.0: invalid version: should be v0 or v1, not v2
```

The payoff is that `example.com/c` and `example.com/c/v2` are different modules, so one program can contain both while its dependencies migrate.

**Minimal version selection.** Go does not pick the newest version that satisfies a constraint, as npm, pip and Cargo do. The modules reference describes MVS as a traversal of the requirement graph from the main module that tracks the highest *required* version of each module; those versions, "the minimum versions that satisfy all requirements", are the build list. Russ Cox's ["Minimal Version Selection"](https://research.swtch.com/vgo-mvs) (2018) gives the reason: the build is reproducible without a lock file, and "the release of a new version has no effect on the build." Traced on three small modules served from a local proxy, where the app requires `c v1.1.0` and `b v1.0.0`, and `b` requires `c v1.2.0`, while `c v1.3.0` has also been published:

```text
$ go mod tidy
go: downloading example.com/c v1.1.0
go: downloading example.com/c v1.2.0
$ diff go.mod.orig go.mod
7c7
< 	example.com/c v1.1.0
---
> 	example.com/c v1.2.0
$ go list -m all
example.com/app
example.com/b v1.0.0
example.com/c v1.2.0
$ go list -m -u example.com/c
example.com/c v1.2.0 [v1.3.0]
```

The highest of the two minimums, v1.2.0, wins; `tidy` records it in the app's own `go.mod` (since Go 1.17 the main module lists every module it builds with); v1.3.0 is reported as available and not used until someone runs `go get example.com/c@v1.3.0`.

**`go.sum`** is not a lock file. It holds a cryptographic hash of each module's zip and of its `go.mod`, which the `go` command checks on download: it protects integrity, while `go.mod` plus MVS determines the versions. Commit both.

**`replace` and workspaces.** A `replace` directive points a module path at a local directory or another version, and the reference is explicit that it applies only in the main module's `go.mod` and is ignored when your module is someone else's dependency. For developing two modules side by side, a workspace is cleaner: `go work init ./shop ./app` writes a `go.work` that builds both from local source without touching either `go.mod`. Commit `go.work` only if the repository really is developed as one workspace; as a personal override it belongs in `.gitignore`.

**Vendoring** copies dependencies into `vendor/`, and the `go` command uses it automatically when it is present (in a module whose `go` line is 1.14 or later). Teams still vendor for hermetic builds without network access, for review of every dependency change in diffs, or because their build system requires it. Many do not, since the module proxy and checksum database already make downloads reproducible.

**Tidiness.** `go mod tidy` adds missing requirements and removes unused ones from `go.mod` and `go.sum`; CI should fail when running it changes anything (the module on vet, staticcheck and CI has a recipe).

## Doc comments are part of the API

`go doc` and pkg.go.dev render the comment directly above each declaration, so the conventions are what make the docs read well. The Go team's "Go Doc Comments" page: every package should have a package comment whose first sentence begins "Package name" (for a command, the program's name); for a multi-file package it should appear in only one file, which is why long ones often live in a `doc.go`. A type's comment says what each instance represents or provides; a function's says what it returns or does; both start with the name being declared, as full sentences. A paragraph starting `Deprecated:` marks an identifier deprecated, which tools and pkg.go.dev act on. Square brackets make doc links (`[io.EOF]`), and since Go 1.19 `gofmt` reformats doc comments to a canonical form.

Staticcheck checks the first-word rule: ST1000 for package comments, ST1020, ST1021 and ST1022 for functions, types and variables. All four are off by default; turn them on in a `staticcheck.conf` for libraries. None of them flags a *missing* comment on an exported name, which Code Review Comments, "Doc Comments", asks for on every one.

## What the community settled on, and where it still argues

The naming rules are settled: Effective Go, Code Review Comments, the blog post and Google's and Uber's guides say the same thing about package names, stutter, `MixedCaps`, initialisms and receivers, and staticcheck encodes most of it. The arguments are about structure.

- **`pkg/`.** Many large, well-known projects have a `pkg/` directory (Kubernetes among them), and the case for it is that it separates Go code from the repository's other top-level directories. The Go team's guidance never mentions it and recommends `internal/`. This course: no `pkg/` in new code; `internal/` for everything you have not decided to support.
- **Package size.** One camp prefers many small packages, one concept each; the other, following the standard library, prefers fewer, larger packages and splits only for a reason. Google's "Package size" guidance sits between them: combine packages that a user must import together, but give something conceptually distinct its own small package. This course: start with fewer packages; a package should have a name you can say in one word and a reason to exist that is not "this file got long".
- **Interfaces in a separate package.** Some codebases put every interface in `ports` or `contracts`. Go's implicit satisfaction makes that unnecessary, and Code Review Comments lists `interfaces` among its meaningless package names. Declare the interface where it is consumed.
- **Vendoring.** A genuine split, decided by build environment more than taste; both are correct.

## When to break the rule

- **Generic package names inside a narrow scope.** `internal/testutil` in a module's test helpers, or a `util` suffix inside a compound name (`httputil`, Google's own example shows `gtutil`), is acceptable because the path and the prefix carry the meaning.
- **Stutter when nothing shorter is clear.** `context.Context` and `time.Time` exist; if the type is the whole package, the repetition is the name.
- **`init` for registration and logically constant tables**, never for I/O, environment or anything that can fail.
- **A `replace` directive in a deployed binary's `go.mod`** is fine for a fork you must carry. In a library it does nothing for your users, so it is the wrong tool there.

## How it fails in production

**Profiling endpoints on the public port.** Symptom: a security scan finds `/debug/pprof/` answering on the public API, or a crawler downloads 30-second CPU profiles and latency jumps while they run. Diagnosis: a transitive blank import of `net/http/pprof` registered handlers on `http.DefaultServeMux`, and the public server passes `nil` as its handler. Fix: serve the public API from its own `http.NewServeMux()`, and mount pprof deliberately on an internal port.

**A `common` package that everything imports.** Symptom: changing one constant rebuilds and redeploys every service in the monorepo; a new dependency of one helper (a cloud SDK) appears in every binary. Diagnosis: `go list -deps` shows `common` under every package, importing half the module. It began as the fix for an import cycle. Fix: dissolve it into packages named for what they provide; move each type to the package that owns its concept.

**A v2 that nobody can upgrade to.** Symptom: users report "invalid version: should be v0 or v1, not v2", or stay on v1 forever. Diagnosis: the library tagged `v2.0.0` without changing its module path. Fix: change the module path to end in `/v2` in `go.mod` and in every import inside the module, then tag a new v2 release; users import the `/v2` path.

**Tests that pass alone and fail together.** Symptom: CI fails intermittently depending on test order or `-run` filters. Diagnosis: package-level state set by one test (a configured source, a filled cache, a registry) is seen by the next; in the second exercise below, run as one process, a test that passes alone fails because an earlier test cached a rate. Fix: move the state into a value each test constructs.

## What a reviewer flags

- **A package named `util`, `common`, `helpers`, `models`, `types` or `base`.** Fix: name it for what it provides, or move its pieces to the packages that use them.
- **Stutter** (`user.UserService`, `config.NewConfig`). Fix: `user.Service`, `config.New`.
- **`GetX`, `Id`, `Url`, `MAX_SIZE`, `self`.** Fix: `X`, `ID`, `URL`, `maxSize`, a one-letter receiver; turn on ST1003 and ST1016 so the linter says it next time.
- **An error variable not named `ErrX`, or an error string with a capital or a full stop.** Fix: ST1012 and ST1005 already report both.
- **A new package with one type in it, or a package per layer.** Fix: merge until each package is a concept.
- **A `pkg/` directory, or an exported package nobody outside the module should use.** Fix: `internal/`.
- **An import of a lower layer from the domain** (`order` importing `postgres` or `net/http`). Fix: an interface in the domain, implemented at the edge.
- **`init` doing I/O, reading the environment, or registering on a global mux.** Fix: a constructor, called from `main`.
- **A mutable package-level variable.** Fix: a field of a value that is passed in.
- **`replace` in a library's `go.mod`, or a committed personal `go.work`.** Fix: remove it; use a workspace locally.
- **An exported name without a doc comment, or one that does not start with the name.** Fix: write it; ST1020 to ST1022 check the form.

## Try it locally

The sandbox compiles one file in one package, so the multi-package rules are for your own machine (Go 1.22 or later; output below is from Go 1.27.1). In an empty directory:

```bash
# 1. Packages by layer, and the cycle they produce.
mkdir -p shop/models shop/services && cd shop
go mod init example.com/shop
cat > models/order.go <<'EOF'
package models

import "example.com/shop/services"

type Order struct{ Cents int64 }

func (o Order) Total() int64 { return o.Cents - services.Discount(o) }
EOF
cat > services/pricing.go <<'EOF'
package services

import "example.com/shop/models"

func Discount(o models.Order) int64 { return o.Cents / 10 }
EOF
go build ./...
```

```text
package example.com/shop/models
	imports example.com/shop/services from order.go
	imports example.com/shop/models from pricing.go: import cycle not allowed
```

```bash
# 2. The fix: the domain declares the interface it needs; pricing imports the domain.
rm -r models services && mkdir -p order pricing
cat > order/order.go <<'EOF'
// Package order is the domain. It imports nothing from the rest of the service.
package order

type Order struct{ Cents int64 }

// A DiscountPolicy decides how much to take off an order.
type DiscountPolicy interface{ Discount(Order) int64 }

func (o Order) Total(p DiscountPolicy) int64 { return o.Cents - p.Discount(o) }
EOF
cat > pricing/pricing.go <<'EOF'
// Package pricing implements the shop's discount rules.
package pricing

import "example.com/shop/order"

// TenPercent takes 10% off every order.
type TenPercent struct{}

func (TenPercent) Discount(o order.Order) int64 { return o.Cents / 10 }
EOF
go build ./... && go list -f '{{.ImportPath}} imports {{.Imports}}' ./...
```

```text
example.com/shop/order imports []
example.com/shop/pricing imports [example.com/shop/order]
```

```bash
# 3. internal/: importable inside this module, nowhere else.
mkdir -p internal/ledger
printf 'package ledger\n\nfunc Post(account string, cents int64) {}\n' > internal/ledger/ledger.go
cd .. && mkdir app && cd app
go mod init example.com/app
printf 'package main\n\nimport "example.com/shop/internal/ledger"\n\nfunc main() { ledger.Post("ada", 100) }\n' > main.go
cd .. && go work init ./shop ./app
cd app && go build .
```

```text
package example.com/app
	main.go:3:8: use of internal package example.com/shop/internal/ledger not allowed
```

The workspace (`go work init`) is what lets `app` find `example.com/shop` on disk without a `replace` directive or a published version; a package outside `internal/`, such as `example.com/shop/order`, can be imported from `app` the same way.

## Exercises

```exercise
id: python-names
title: "Make it idiomatic: names a Go reviewer would accept"
prompt: |
  This invoice package works and its tests pass. It was written with
  Python's naming habits, and the style checks this exercise turns on
  (staticcheck's ST1003, ST1016, ST1020, ST1021 and ST1022, plus the
  defaults) report about thirty problems.

  Rename and re-document it the way a Go reviewer expects: `MixedCaps`
  everywhere, initialisms in one case (`ID`, `URL`), the error variable
  named `ErrX` and error strings in lower case without a full stop, short
  receiver names that are the same in every method of a type, and a doc
  comment on every exported name that starts with that name. Accessors do
  not start with `Get`; and an accessor with no invariant behind it can
  simply be an exported field.

  Done when the tests still pass and the checks are quiet. The tests use
  only `ParseInvoice`, `NewInvoiceStore`, `Add`, `Find` and `Total`, so
  those keep their names; one test checks that every exported name still
  has a doc comment, and the exercise forbids methods whose names start
  with `Get`.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"strconv"
    	"strings"
    )

    // the most lines one invoice may have
    const MAX_LINES = 100

    // returned by Find when no invoice has the ID
    var InvoiceMissing = errors.New("Invoice not found.")

    // one line of an invoice
    type LineItem struct {
    	ProductUrl string
    	Quantity   int
    	Unit_Cents int64
    }

    // an invoice for one customer
    type Invoice struct {
    	Id         string
    	customerId string
    	Lines      []LineItem
    }

    // returns the invoice total in cents
    func (self *Invoice) Total() int64 {
    	var total int64
    	for _, l := range self.Lines {
    		total += int64(l.Quantity) * l.Unit_Cents
    	}
    	return total
    }

    // returns the customer the invoice is for
    func (inv *Invoice) GetCustomerId() string {
    	return inv.customerId
    }

    // parses "id;customer;url*quantity@cents;..." into an invoice
    func ParseInvoice(text string) (*Invoice, error) {
    	fields := strings.Split(text, ";")
    	if len(fields) < 2 {
    		return nil, fmt.Errorf("Malformed invoice %q.", text)
    	}
    	inv := &Invoice{Id: fields[0], customerId: fields[1]}
    	for _, raw := range fields[2:] {
    		line, err := parse_line(raw)
    		if err != nil {
    			return nil, err
    		}
    		inv.Lines = append(inv.Lines, line)
    	}
    	return inv, nil
    }

    func parse_line(raw string) (LineItem, error) {
    	url, rest, ok1 := strings.Cut(raw, "*")
    	qty, cents, ok2 := strings.Cut(rest, "@")
    	if !ok1 || !ok2 {
    		return LineItem{}, fmt.Errorf("Malformed line %q.", raw)
    	}
    	q, err := strconv.Atoi(qty)
    	if err != nil {
    		return LineItem{}, fmt.Errorf("Bad quantity in %q: %w", raw, err)
    	}
    	c, err := strconv.ParseInt(cents, 10, 64)
    	if err != nil {
    		return LineItem{}, fmt.Errorf("Bad price in %q: %w", raw, err)
    	}
    	return LineItem{ProductUrl: url, Quantity: q, Unit_Cents: c}, nil
    }

    // keeps invoices in memory
    type InvoiceStore struct {
    	invoices map[string]*Invoice
    }

    // creates an empty store
    func NewInvoiceStore() *InvoiceStore {
    	return &InvoiceStore{invoices: make(map[string]*Invoice)}
    }

    // adds an invoice, refusing one with too many lines
    func (store *InvoiceStore) Add(inv *Invoice) error {
    	if len(inv.Lines) > MAX_LINES {
    		return fmt.Errorf("Invoice %s has %d lines; the maximum is %d.", inv.Id, len(inv.Lines), MAX_LINES)
    	}
    	store.invoices[inv.Id] = inv
    	return nil
    }

    // looks up an invoice by its ID
    func (s *InvoiceStore) Find(invoiceId string) (*Invoice, error) {
    	inv, ok := s.invoices[invoiceId]
    	if !ok {
    		return nil, InvoiceMissing
    	}
    	return inv, nil
    }
test_file:
  go: |
    package exercise

    import (
    	_ "embed"
    	"go/ast"
    	"go/parser"
    	"go/token"
    	"strings"
    	"testing"
    )

    const sample = "inv-7;cust-42;https://shop.example/p/1*2@1250;https://shop.example/p/9*1@499"

    func TestParsesAndTotalsAnInvoice(t *testing.T) {
    	inv, err := ParseInvoice(sample)
    	if err != nil {
    		t.Fatalf("ParseInvoice(%q) returned error %v", sample, err)
    	}
    	if got := inv.Total(); got != 2999 {
    		t.Errorf("Total() = %d, want 2999 (2 x 1250 + 1 x 499)", got)
    	}
    }

    func TestRejectsAMalformedLine(t *testing.T) {
    	if _, err := ParseInvoice("inv-8;cust-42;no-quantity-here"); err == nil {
    		t.Error("ParseInvoice accepted a line with no quantity; want an error")
    	}
    }

    func TestFindsAnInvoiceItWasGiven(t *testing.T) {
    	store := NewInvoiceStore()
    	inv, _ := ParseInvoice(sample)
    	if err := store.Add(inv); err != nil {
    		t.Fatalf("Add returned error %v", err)
    	}
    	got, err := store.Find("inv-7")
    	if err != nil || got != inv {
    		t.Errorf("Find(%q) = %v, %v; want the invoice that was added", "inv-7", got, err)
    	}
    }

    func TestReportsAMissingInvoice(t *testing.T) {
    	_, err := NewInvoiceStore().Find("inv-404")
    	if err == nil || !strings.Contains(strings.ToLower(err.Error()), "not found") {
    		t.Errorf("Find of a missing invoice returned %v, want an error saying it was not found", err)
    	}
    }

    func TestRefusesAnInvoiceWithTooManyLines(t *testing.T) {
    	text := "inv-9;cust-42" + strings.Repeat(";https://shop.example/p/1*1@100", 101)
    	inv, err := ParseInvoice(text)
    	if err != nil {
    		t.Fatalf("ParseInvoice returned error %v", err)
    	}
    	if err := NewInvoiceStore().Add(inv); err == nil {
    		t.Error("Add accepted an invoice with 101 lines; want an error (the maximum is 100)")
    	}
    }

    //go:embed exercise.go
    var source string

    // TestEveryExportedNameIsDocumented checks that each exported declaration in
    // exercise.go has a doc comment. (Staticcheck checks how each one begins.)
    func TestEveryExportedNameIsDocumented(t *testing.T) {
    	f, err := parser.ParseFile(token.NewFileSet(), "exercise.go", source, parser.ParseComments)
    	if err != nil {
    		t.Fatalf("parsing exercise.go: %v", err)
    	}
    	for _, decl := range f.Decls {
    		switch d := decl.(type) {
    		case *ast.FuncDecl:
    			if d.Name.IsExported() && d.Doc == nil {
    				t.Errorf("func %s has no doc comment", d.Name.Name)
    			}
    		case *ast.GenDecl:
    			for _, spec := range d.Specs {
    				switch s := spec.(type) {
    				case *ast.TypeSpec:
    					if s.Name.IsExported() && d.Doc == nil && s.Doc == nil {
    						t.Errorf("type %s has no doc comment", s.Name.Name)
    					}
    				case *ast.ValueSpec:
    					for _, n := range s.Names {
    						if n.IsExported() && d.Doc == nil && s.Doc == nil {
    							t.Errorf("%s %s has no doc comment", d.Tok, n.Name)
    						}
    					}
    				}
    			}
    		}
    	}
    }
lints: [ST1003, ST1016, ST1020, ST1021, ST1022]
forbid:
  - pattern: 'func\s*\([^)]*\)\s*Get[A-Z]'
    message: "Go accessors are named for what they return: Owner(), not GetOwner(). If there is no invariant to protect, an exported field is simpler still."
hints:
  - "Read staticcheck's messages from the top: most of them say exactly what the new name should be."
  - "A doc comment begins with the name it documents, and may start with an article for a type: `// An Invoice is ...`, `// Total returns ...`, `// MaxLines is ...`."
  - "Nothing outside the type needs to protect the customer field. Export it (with the initialism in one case) and delete the accessor."
```

```exercise
id: converter-state
title: "Fix it: package-level state shared by every converter"
prompt: |
  `Converter` turns amounts into euros using a rate source, and caches each
  rate after its first lookup. It was written the way a Python module keeps
  a cache: a package-level map filled in by `init`, and a package-level
  source that `NewConverter` overwrites. With one converter per process it
  works. This service makes one per tenant, and every tenant now gets
  whichever source was configured last and whichever rates were cached
  first.

  Make the state belong to each `Converter`: its source and its cache are
  set up by `NewConverter`, so two converters share nothing. A zero
  `Converter` (one not made by `NewConverter`) should return an error that
  says so, not panic. A reviewer will also ask whether the cache is safe
  when one converter is used from several goroutines.

  Done when the tests pass and the checks are quiet. This exercise forbids
  `init` functions and package-level variables in your file.
languages: [go]
starter:
  go: |
    package exercise

    import "fmt"

    // RateSource returns how many euros one unit of a currency is worth.
    type RateSource func(code string) (float64, error)

    // The rates fetched so far and where they come from, set up once for the
    // whole program, like a module-level dict in Python.
    var (
    	rates  map[string]float64
    	source RateSource
    )

    func init() {
    	rates = map[string]float64{"EUR": 1}
    }

    // Converter converts amounts into euros.
    type Converter struct{}

    // NewConverter returns a Converter that looks rates up in src and caches
    // each one after its first use.
    func NewConverter(src RateSource) *Converter {
    	source = src
    	return &Converter{}
    }

    // ToEuros converts amount, in the currency with the given code, into euros.
    func (c *Converter) ToEuros(amount float64, code string) (float64, error) {
    	rate, ok := rates[code]
    	if !ok {
    		var err error
    		rate, err = source(code)
    		if err != nil {
    			return 0, fmt.Errorf("rate for %s: %w", code, err)
    		}
    		rates[code] = rate
    	}
    	return amount * rate, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"testing"
    )

    // fixed returns a RateSource with the given rates; calls counts its lookups.
    func fixed(table map[string]float64, calls *int) RateSource {
    	return func(code string) (float64, error) {
    		*calls++
    		rate, ok := table[code]
    		if !ok {
    			return 0, errors.New("unknown currency")
    		}
    		return rate, nil
    	}
    }

    func convert(t *testing.T, c *Converter, amount float64, code string) float64 {
    	t.Helper()
    	got, err := c.ToEuros(amount, code)
    	if err != nil {
    		t.Fatalf("ToEuros(%v, %q) returned error %v", amount, code, err)
    	}
    	return got
    }

    func TestConvertsWithItsSource(t *testing.T) {
    	var calls int
    	c := NewConverter(fixed(map[string]float64{"USD": 0.9}, &calls))
    	if got := convert(t, c, 100, "USD"); got != 90 {
    		t.Errorf("ToEuros(100, USD) = %v, want 90", got)
    	}
    }

    func TestLooksUpEachRateOnce(t *testing.T) {
    	var calls int
    	c := NewConverter(fixed(map[string]float64{"USD": 0.9}, &calls))
    	convert(t, c, 100, "USD")
    	convert(t, c, 50, "USD")
    	if calls != 1 {
    		t.Errorf("source called %d times for two USD conversions, want 1", calls)
    	}
    }

    func TestEurosNeedNoLookup(t *testing.T) {
    	var calls int
    	c := NewConverter(fixed(nil, &calls))
    	if got := convert(t, c, 12.5, "EUR"); got != 12.5 || calls != 0 {
    		t.Errorf("ToEuros(12.5, EUR) = %v after %d lookups, want 12.5 after 0", got, calls)
    	}
    }

    func TestEachConverterUsesItsOwnSource(t *testing.T) {
    	var callsA, callsB int
    	a := NewConverter(fixed(map[string]float64{"USD": 0.9}, &callsA))
    	b := NewConverter(fixed(map[string]float64{"USD": 0.95}, &callsB))
    	if got := convert(t, a, 100, "USD"); got != 90 {
    		t.Errorf("tenant A: ToEuros(100, USD) = %v, want 90 (from A's source)", got)
    	}
    	if got := convert(t, b, 100, "USD"); got != 95 {
    		t.Errorf("tenant B: ToEuros(100, USD) = %v, want 95 (from B's source)", got)
    	}
    }

    func TestConvertersDoNotShareCachedRates(t *testing.T) {
    	var callsA, callsB int
    	a := NewConverter(fixed(map[string]float64{"USD": 0.9}, &callsA))
    	convert(t, a, 100, "USD")
    	b := NewConverter(fixed(map[string]float64{"USD": 0.95}, &callsB))
    	if got := convert(t, b, 100, "USD"); got != 95 {
    		t.Errorf("tenant B after tenant A: ToEuros(100, USD) = %v, want 95 (B's rate, not A's cached one)", got)
    	}
    }

    func TestAZeroConverterReturnsAnError(t *testing.T) {
    	var c Converter
    	defer func() {
    		if r := recover(); r != nil {
    			t.Errorf("ToEuros on a zero Converter panicked (%v); want an error saying it has no source", r)
    		}
    	}()
    	if _, err := c.ToEuros(1, "USD"); err == nil {
    		t.Error("ToEuros on a zero Converter returned no error; want one saying it has no source")
    	}
    }
forbid:
  - pattern: '\bfunc\s+init\s*\('
    message: "No init: whatever a Converter needs is set up by NewConverter, where a caller can see it and a test can control it."
  - pattern: '(?m)^var\b'
    message: "No package-level variables: the source and the cache belong to each Converter, so two converters share nothing."
hints:
  - "Which values differ between two tenants? Those are fields of Converter, not package variables."
  - "NewConverter is where the cache is made (with EUR already in it). A zero Converter has a nil source: check for it before using it."
  - "Two goroutines calling ToEuros on one Converter both touch the map. A `sync.Mutex` field guards it."
```

## Senior signals

- You treat a package as the unit of naming, visibility, compilation and API, and design each exported name as it reads after the dot.
- You name packages for what they provide, dissolve `util` and `common` instead of growing them, and never organise packages by layer.
- You read an import-cycle error as an edge pointing the wrong way, and fix it with an interface in the consumer, a type moved down, or a merge, in that order.
- You keep a module's public surface small with `internal/`, start new services flat with `cmd/` for binaries, and can explain why `golang-standards/project-layout` is not a standard.
- You avoid `init` and mutable package-level state, can say when global state is acceptable (logically constant, or unobservable), and know which standard-library imports register things globally.
- You can explain minimal version selection, the `/v2` rule and what `go.sum` protects, and you use workspaces rather than committed `replace` directives for local development.
- You turn on staticcheck's naming and doc-comment checks for libraries and know which rules (stutter, `Get`, missing docs) no default check enforces.

## Check yourself

```quiz
- q: >-
    Package example.com/shop/orders imports example.com/shop/billing to compute an invoice, and billing imports orders to read an Order's line items. Neither package has an init function and each uses only the other's types and functions. What happens?
  options: ["It builds: Go resolves the cycle because no init depends on it", "It fails to build with \"import cycle not allowed\"", "It builds only if one import is moved inside a function", "It builds, but initialization order between the two is unspecified"]
  answer: 1
  explanation: >-
    The specification makes it illegal for a package to import itself directly or indirectly, and the go command reports the cycle before compiling anything. It does not matter what the packages use or whether they have init functions. Go has no function-level imports, so the Python trick of importing late does not exist; the fix is to invert an edge with an interface, move the shared type down, or merge the packages.
- q: |-
    A reviewer reads this file. Which change do they ask for?

    ```go
    package user

    type User struct{ ID, Name string }

    type UserService struct{ users map[string]User }

    func NewUserService() *UserService {
    	return &UserService{users: map[string]User{}}
    }

    func (s *UserService) GetUserByID(id string) (User, bool) {
    	u, ok := s.users[id]
    	return u, ok
    }
    ```
  options: ["Rename the receiver from `s` to `service` for clarity", "Rename to `user.Service`, `user.NewService` and `ByID`", "Move `UserService` into a package named `services`", "Rename `GetUserByID` to `GetUserById` to match Go style"]
  answer: 1
  explanation: >-
    Callers write user.UserService and user.NewUserService, which stutter; user.Service and user.NewService say the same thing once. GetUserByID repeats the type and adds a Get that Go does not use for accessors. A services package organises by layer, which leads to import cycles; one-letter receivers are the convention; and ID is the correct initialism, which ST1003 enforces.
- q: >-
    A module example.com/shop contains example.com/shop/internal/ledger. Which of these packages may NOT import it?
  options: ["`example.com/shop`", "`example.com/shoptools/migrate`", "`example.com/shop/internal/ledger/ledgertest`", "`example.com/shop/cmd/api`"]
  answer: 1
  explanation: >-
    Code in or below a directory named internal is importable only by code in the tree rooted at the parent of internal, here example.com/shop and everything below it. example.com/shoptools/migrate shares a prefix of characters but not a path element, so it is outside that tree and gets "use of internal package ... not allowed".
- q: >-
    Your service requires example.com/c v1.1.0. One dependency requires c v1.4.0 and another requires c v1.2.0. The latest published version of c is v1.6.0. Which version does the build use?
  options: ["None: the conflicting requirements fail the build", "v1.6.0, the newest compatible release", "v1.4.0, the highest of the required minimums", "v1.1.0, because the main module's requirement wins"]
  answer: 2
  explanation: >-
    Minimal version selection takes, for each module, the highest version that anything in the graph requires, because every requirement is a minimum and v1.4.0 satisfies all three. It never picks a version nobody asked for, so v1.6.0 is used only after someone runs go get to require it. The main module's own requirement is just one minimum among the others, and different minimums are not a conflict.
- q: |-
    A reviewer reads this package. Which change do they ask for?

    ```go
    package store

    import (
    	"database/sql"
    	"log"
    	"os"
    )

    var db *sql.DB

    func init() {
    	var err error
    	db, err = sql.Open("pgx", os.Getenv("DATABASE_URL"))
    	if err != nil {
    		log.Fatal(err)
    	}
    }
    ```
  options: ["A `New(db *sql.DB) *Store` constructor, with `main` opening the database", "Move `init` into its own file, `init.go`, so it is easy to find", "Replace `log.Fatal` with `panic`, so callers can recover", "Wrap the body of `init` in a `sync.Once` so it runs only once"]
  answer: 0
  explanation: >-
    The package reads the environment and opens a connection as a side effect of being imported, before main runs, with no way to return an error, to use a different database in a test, or to have two stores. A constructor that takes its dependency, called from main, fixes all of those. init already runs exactly once, a panic in init cannot be recovered by callers, and moving the code to another file changes nothing.
```
