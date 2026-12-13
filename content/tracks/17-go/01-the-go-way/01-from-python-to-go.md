---
slug: from-python-to-go
title: "From Python to Go: the port that compiles and the code a reviewer expects"
description: What a faithful Python-to-Go port looks like (a base class rebuilt from embedding, getters, panic for exceptions, an interface per type, a utils package), the five moves that turn it into Go, the stance behind them, and gofmt, go vet and staticcheck as the tools that hold a team to it, with the difference measured.
minutes: 55
difficulty: medium
tags: [go, golang, idioms, gofmt, go-vet, staticcheck, naming, errors, interfaces, languages]
---
Here is a Python module that has run in production for two years. It keeps customer accounts, bills them by plan, and lets support deactivate one:

```python
class Account:
    def __init__(self, account_id: str, email: str):
        self.account_id = account_id
        self.email = email
        self.active = True

    def monthly_fee_cents(self) -> int:
        raise NotImplementedError


class FreeAccount(Account):
    def monthly_fee_cents(self) -> int:
        return 0


class TeamAccount(Account):
    def __init__(self, account_id: str, email: str, seats: int):
        super().__init__(account_id, email)
        self.seats = seats

    def monthly_fee_cents(self) -> int:
        return 1200 * self.seats


class AccountNotFound(Exception):
    pass


class AccountRepository:
    def __init__(self):
        self._accounts: dict[str, Account] = {}

    def add(self, account: Account) -> None:
        self._accounts[account.account_id] = account

    def get(self, account_id: str) -> Account:
        try:
            return self._accounts[account_id]
        except KeyError:
            raise AccountNotFound(account_id) from None

    def monthly_revenue_cents(self) -> int:
        return sum(a.monthly_fee_cents() for a in self._accounts.values() if a.active)

    def active_emails(self) -> list[str]:
        return sorted(a.email for a in self._accounts.values() if a.active)


def deactivate(repo: AccountRepository, account_id: str) -> bool:
    try:
        repo.get(account_id).active = False
        return True
    except AccountNotFound:
        return False
```

The team is moving the service to Go, and the first port is a faithful one. Every Python construct gets its nearest Go equivalent. The base class becomes a struct that the subclasses embed, and the abstract method panics:

```go
// AccountInterface is what every kind of account can do.
type AccountInterface interface {
	GetAccountId() string
	GetEmail() string
	SetEmail(email string)
	IsActive() bool
	SetActive(active bool)
	MonthlyFeeCents() int
}

// BaseAccount holds what every account has, like the Python base class.
type BaseAccount struct {
	accountId string
	email     string
	active    bool
}

func NewBaseAccount(accountId, email string) BaseAccount {
	return BaseAccount{accountId: accountId, email: email, active: true}
}

func (this *BaseAccount) GetAccountId() string  { return this.accountId }
func (this *BaseAccount) GetEmail() string      { return this.email }
func (this *BaseAccount) SetEmail(email string) { this.email = email }
func (this *BaseAccount) IsActive() bool        { return this.active }
func (this *BaseAccount) SetActive(active bool) { this.active = active }

// MonthlyFeeCents is "abstract": every subclass must override it.
func (this *BaseAccount) MonthlyFeeCents() int { panic("not implemented") }
```

The repository gets an interface "so that it can be mocked", `raise` becomes `panic`, and the comprehensions become a chain of generic helpers from a new `utils` package:

```go
// AccountRepository is declared up front, "so that it can be mocked".
type AccountRepository interface {
	Add(account AccountInterface)
	Get(accountId string) AccountInterface
	MonthlyRevenueCents() int
	ActiveEmails() []string
}

type InMemoryAccountRepository struct {
	accounts map[string]AccountInterface
}

func NewInMemoryAccountRepository() AccountRepository {
	return &InMemoryAccountRepository{accounts: map[string]AccountInterface{}}
}

func (this *InMemoryAccountRepository) Add(account AccountInterface) {
	this.accounts[account.GetAccountId()] = account
}

// Get panics with AccountNotFoundError, as the Python raised AccountNotFound.
func (this *InMemoryAccountRepository) Get(accountId string) AccountInterface {
	account, ok := this.accounts[accountId]
	if !ok {
		panic(AccountNotFoundError{AccountId: accountId})
	}
	return account
}

func (this *InMemoryAccountRepository) MonthlyRevenueCents() int {
	return Sum(Map(Filter(slices.Collect(maps.Values(this.accounts)), AccountInterface.IsActive), AccountInterface.MonthlyFeeCents))
}
```

And `try`/`except` becomes a deferred `recover`:

```go
// Deactivate reports whether the account existed, as the Python's
// try/except did.
func Deactivate(repo AccountRepository, accountId string) (success bool) {
	defer func() {
		if r := recover(); r != nil {
			if _, ok := r.(AccountNotFoundError); ok {
				success = false
				return
			}
			panic(r)
		}
	}()
	repo.Get(accountId).SetActive(false)
	return true
}
```

None of this is wrong in the sense a compiler cares about. It builds, `go vet` is silent, and a scenario of 1,000 accounts prints exactly what the Python printed: revenue of 3,597,600 cents, 999 active accounts after one deactivation, `false` for an unknown ID. The engineer who wrote it did careful work. A Go reviewer still sends it back, and staticcheck, with two of its optional naming checks turned on, starts the review:

```text
$ staticcheck -checks inherit,ST1003,ST1016 port.go
port.go:25:2: struct field accountId should be accountID (ST1003)
port.go:30:21: func parameter accountId should be accountID (ST1003)
port.go:34:7: receiver name should be a reflection of its identity; don't use generic names such as "this" or "self" (ST1006)
port.go:34:26: method GetAccountId should be GetAccountID (ST1003)
port.go:35:7: receiver name should be a reflection of its identity; don't use generic names such as "this" or "self" (ST1006)
… 18 more findings of the same two kinds cut
```

The human part of the review is longer. A panic crosses a public method, so any caller of `Get` other than `Deactivate` crashes on an unknown ID. A new account type that forgets to override `MonthlyFeeCents` compiles and panics on the first invoice run. `AccountRepository` has one implementation and no consumer that asked for it. Six accessor methods guard four fields that have no invariant. The revenue line is 128 characters of nested calls doing what a four-line loop does, and it allocates three intermediate slices to do it. Every name is a little longer than Go's taste, and the receivers are called `this`.

This lesson is about that review. It names the stance Go's community writes code from, then takes the port apart in five moves, each a convention with its mechanism and its source. It assumes the mechanics in [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) (interfaces as two words, `error` as a value, goroutines) and does not repeat them. All measurements are from Go 1.27.1 on a 32-thread Ryzen 9 9950X3D under WSL2.

## The stance: code for the reader who is not you

Go's style documents disagree on details and agree on one thing: the person who matters is the reader, and the reader is not you. Google's Go style guide lists five principles "in order of importance": clarity, simplicity, concision, maintainability, consistency. Its section on clarity says that clarity "is to be viewed through the lens of the reader, not the author of the code. It is more important that code be easy to read than easy to write." Go Code Review Comments makes the same point about tests, in "Useful Test Failures": "Assume that the person debugging your failing test is not you, and is not your team."

That one decision explains most of what feels strange to a Python engineer:

- **One obvious way.** If every codebase writes a loop the same way, a reader can skim it. If one team uses `Map`/`Filter`, another `lo.Map`, and a third an iterator chain, every reader must learn three dialects. Google's guide calls the preference "least mechanism": reach for a core language construct (its examples are "a channel, slice, map, loop, or struct") before the standard library, and the standard library before anything else.
- **Little abstraction.** Google's guide lists, among the marks of simple code, that it "does not have unnecessary levels of abstraction" and that it "may often be mutually exclusive with 'clever' code". It is blunt about the price of interfaces: they "by definition remove information from the context in which they are used", and an editor can jump from a call on a concrete type to its implementation but only to the interface definition otherwise.
- **The same look everywhere.** Formatting is not a choice (`gofmt` makes it), and naming has a short, written-down rulebook. Two Go files from different companies usually look more alike than two Python files from the same team.

Two of Rob Pike's Go Proverbs carry the stance in a line each: "Clear is better than clever." and "A little copying is better than a little dependency." The second is the one Python engineers resist longest. It says that four lines repeated in two places cost the reader less than an import they must open to understand.

Effective Go, the language's oldest style document, opens with the warning this lesson is built on: "A straightforward translation of a C++ or Java program into Go is unlikely to produce a satisfactory result—Java programs are written in Java, not Go." Its next sentence gives the reason the conventions matter: knowing them means "programs you write will be easy for other Go programmers to understand." (Effective Go also now carries a note that it was written for Go's 2009 release and is not actively updated, so it says nothing about generics or modules. Its advice on naming, formatting and errors has not moved.)

## Five moves from the port to Go

Each move below removes one Python habit. Each says what the habit costs in Go, what replaces it, and where the community wrote the rule down.

### 1. Return errors; do not raise them

`panic` looks like `raise` and `recover` looks like `except`, and that resemblance is the trap. A panic stops the current function and unwinds the goroutine's stack, running deferred calls. Effective Go's section "Recover" gives the rule that matters: if the unwinding "reaches the top of the goroutine's stack, the program dies". `recover` stops it only when called directly from a deferred function in the same goroutine. There is no caller-side `except` for a panic raised anywhere else. Python moves an exception from a worker thread to the caller when you call `future.result()`; Go has nothing that does this for a panic.

The port's `Deactivate` works because the panic and the `recover` happen to be in the same goroutine. Make the obvious next change, deactivating a batch concurrently, and the process dies instead of returning an error:

```go
// DeactivateAll looks like Python's try/except around a thread pool.
func DeactivateAll(ids []string) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = r.(AccountNotFoundError) // never runs: the panic is in another goroutine
		}
	}()
	var wg sync.WaitGroup
	for _, id := range ids {
		wg.Go(func() { get(id) })
	}
	wg.Wait()
	return nil
}
```

```text
panic: account acct-9 not found [recovered, repanicked]

goroutine 8 [running]:
sync.(*WaitGroup).Go.func1.1()
	/…/src/sync/waitgroup.go:251 +0x45
…
main.get(...)
	/…/goroutine_panic.go:19
```

(The "recovered, repanicked" is `wg.Go` itself: it recovers the panic only to raise it again without calling `Done`, so that `Wait` cannot return while the process is dying.) The idiom moves the failure into the return type, where the caller can see it and the compiler makes them hold it:

```go
// ErrNotFound is returned, wrapped, when no account has the requested ID.
var ErrNotFound = errors.New("account not found")
```

```go
// Account returns the account with the given ID.
func (s *Store) Account(id string) (*Account, error) {
	a, ok := s.accounts[id]
	if !ok {
		return nil, fmt.Errorf("account %q: %w", id, ErrNotFound)
	}
	return a, nil
}

// Deactivate marks the account with the given ID inactive.
func (s *Store) Deactivate(id string) error {
	a, err := s.Account(id)
	if err != nil {
		return err
	}
	a.Active = false
	return nil
}
```

A caller that wants the old boolean writes `errors.Is(err, accounts.ErrNotFound)`. The `%w` verb wraps the sentinel so that `errors.Is` still finds it under the added context; the errors module of this track covers wrapping, sentinels and error types in full. The source for the move is Go Code Review Comments, "Don't Panic": "Don't use panic for normal error handling. Use error and multiple return values." Its "Handle Errors" section adds that a returned error is to be handled, returned, or "in truly exceptional situations", turned into a panic.

Speed is not the argument, and it is worth knowing that before someone makes it in review. Measured, a deactivation of an unknown ID took 143 to 155 ns with one allocation in the port, and 110 to 174 ns with three allocations in the rewrite, where `fmt.Errorf` builds the wrapped error. The arguments are the ones above: a panic is invisible in the signature, it cannot cross a goroutine, and `recover` catches whatever else panicked on the way (a nil-map write, an index out of range) unless the handler checks the type as the port's does.

### 2. An interface where there are two implementations, or a consumer that needs one

The port has two interfaces, and neither earns its place.

`AccountInterface` exists because Python had a base class. Ask what the subclasses varied: a fee per seat. That is data, not behaviour. In Go, a variation that is data becomes a field:

```go
// A Plan is what an account pays per seat each month.
type Plan struct {
	Name         string
	CentsPerSeat int
}

var (
	Free = Plan{Name: "free", CentsPerSeat: 0}
	Team = Plan{Name: "team", CentsPerSeat: 1200}
)
```

Three types, an interface and a panicking "abstract" method collapse into one struct. The failure the port invited disappears with them: in the port, an `EnterpriseAccount` that embeds `BaseAccount` and forgets the override compiles, because the embedded method satisfies the interface, and panics at run time:

```text
$ go run forgotten_override.go
panic: not implemented

goroutine 1 [running]:
main.(*BaseAccount).MonthlyFeeCents(...)
	/…/forgotten_override.go:16
```

When the variants really do differ in behaviour (an enterprise contract priced by a call to a billing service), an interface with the one or two methods the caller uses is right, and the compiler then checks that every implementation has them, because there is no base type to inherit a panicking default from. How embedding actually works, and why it is not inheritance, is the subject of [Composition over inheritance](/learn/go/the-go-way/composition-over-inheritance).

`AccountRepository` is the other habit: an interface declared next to its only implementation, returned by the constructor, "for mocking". Go Code Review Comments, "Interfaces", rejects each part. Go interfaces "generally belong in the package that uses values of the interface type, not the package that implements those values." "Do not define interfaces on the implementor side of an API 'for mocking'." And "Do not define interfaces before they are used: without a realistic example of usage, it is too difficult to see whether an interface is even necessary, let alone what methods it ought to contain." The constructor returns `*Store`. A consumer that wants to substitute a fake declares the one-method interface it calls, in its own package, and `*Store` satisfies it without knowing. The mechanism, implicit satisfaction, and the cases where a producer-side interface is right, are [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces).

### 3. Fields, not getters

The port hides four fields behind six methods because private-with-accessors is what encapsulation looked like where its author came from. Python itself never did this (attributes are public, and `@property` arrives only when there is logic to run), and Go does not either. A Go struct field is exported by its capital letter, and a field with no invariant to protect is simply exported:

```go
// An Account is one customer's subscription.
type Account struct {
	ID     string
	Email  string
	Active bool
	Plan   Plan
	Seats  int
}

// MonthlyFeeCents is what the account is billed each month.
func (a *Account) MonthlyFeeCents() int {
	return a.Plan.CentsPerSeat * a.Seats
}
```

When a method is warranted, it is named for the noun. Effective Go, "Getters": "it's neither idiomatic nor necessary to put Get into the getter's name. If you have a field called owner (lower case, unexported), the getter method should be called Owner (upper case, exported), not GetOwner." Google's style decisions, "Getters", is stricter: names "should not use a Get or get prefix, unless the underlying concept uses the word 'get' (e.g. an HTTP GET)", and a method that does real work should say so with a word like `Compute` or `Fetch`. Note what Effective Go does *not* say: it says there is "nothing wrong with providing getters and setters yourself". The rule is about names and about need; [Composition over inheritance](/learn/go/the-go-way/composition-over-inheritance) covers when a type should keep its fields unexported and offer methods instead.

### 4. A loop, not a pipeline

The comprehension became `Sum(Map(Filter(slices.Collect(maps.Values(…)), …), …))`. It reads inside out, and it is expensive: `slices.Collect` and `Filter` grow their slices by repeated `append`, and `Map` allocates a third. The rewrite is a loop:

```go
// MonthlyRevenueCents is what the active accounts are billed each month.
func (s *Store) MonthlyRevenueCents() int {
	total := 0
	for _, a := range s.accounts {
		if a.Active {
			total += a.MonthlyFeeCents()
		}
	}
	return total
}
```

Measured over 1,000 accounts with `testing.Benchmark`, three runs each: the pipeline took 40 to 45 µs and made 19 allocations per call; the loop took 5.6 to 6.3 µs and made none. Most of the loop's time is walking the map. The proverb "A little copying is better than a little dependency" is the source, and Google's "least mechanism" is the same rule stated for a codebase.

This is not a rule against the standard library's generic functions. `slices.Sort`, `slices.Contains` and `slices.IndexFunc` (Go 1.21) each name one operation that a reader recognises, and `ActiveEmails` in the rewrite uses `slices.Sort` happily. Go 1.27's `slices`, `maps` and `iter` packages still have no `Map` or `Filter`; check with `go doc slices`. Iterators and when a generic helper pays are the subject of the generics lesson in the next module.

### 5. Names to Go's taste

The last move is the one staticcheck began. Go Code Review Comments has a short section for each rule:

- **Receiver Names.** "Don't use generic names such as 'me', 'this' or 'self'… In Go, the receiver of a method is just another parameter and therefore, should be named accordingly." Use a one- or two-letter abbreviation of the type (`s` for `Store`, `a` for `Account`), the same in every method. ST1006, on by default, enforces the first half; ST1016, off by default, the second.
- **Variable Names.** "Variable names in Go should be short rather than long." The rule behind it: "the further from its declaration that a name is used, the more descriptive the name must be." `accountId` as a parameter of a three-line method is `id`; a package-level variable earns its full name.
- **Mixed Caps.** `maxLength`, never `max_length` or `MAX_LENGTH`, "even when it breaks conventions in other languages." The capital letter is not style: it is what exports a name.
- **Initialisms.** "ServeHTTP not ServeHttp", and "appID instead of appId". ST1003 checks both this and underscores.
- **Package Names.** A caller writes the package name every time, so do not repeat it: in package `accounts`, the type is `Store`, which callers read as `accounts.Store`, not `accounts.AccountRepository`. The same section names `util` among the "meaningless package names" to avoid. The port's `utils` package is gone in the rewrite, because nothing is left in it.

Naming in depth (stutter, package names that say what a package provides, `internal/`) is [Packages and naming](/learn/go/the-go-way/packages-and-naming).

## The result, measured

Put side by side, the three versions measure like this. Line counts exclude blank lines, comments and each program's `main`, and the exported names are every type, function, method, field and interface method a caller could reach (counted with `go/ast` by a script beside the examples):

| | Python | Go port | Go rewrite |
|---|---|---|---|
| Lines of code | 38 | 115 | 69 |
| Exported names a caller must learn | (no export control) | 40 | 20 |
| `MonthlyRevenueCents`, 1,000 accounts | | 40 to 45 µs, 19 allocations | 5.6 to 6.3 µs, 0 allocations |
| `Deactivate` of an unknown ID | | 143 to 155 ns, 1 allocation | 110 to 174 ns, 3 allocations |
| Findings from staticcheck with ST1003 and ST1016 | | 23 | 0 |

The rewrite is still longer than the Python, and that is honest Go: explicit `if err != nil`, loops instead of comprehensions. What it removes is ceremony. Half the exported surface went, and with it every name a new reader had to learn without learning anything about accounts.

## `gofmt` is a social contract

Effective Go's section "Formatting" opens: "Formatting issues are the most contentious but the least consequential." Go's answer was to remove the decision. `gofmt` reads a file and prints it in the one canonical layout, and Google's guide states the consequence plainly: "All Go source files must conform to the format outputted by the gofmt tool." A Go code review never discusses indentation, brace placement or alignment, because nobody chose them. The proverb puts it as "Gofmt's style is no one's favorite, yet gofmt is everyone's favorite."

Here is a file as a newcomer might type it. It compiles:

```go
package accounts

import (
	"strings"
	"fmt"
)

type Account struct {
    ID string
    Email string // where invoices go
    Seats int // billed per seat
}

func describe(a Account) string {
    account_email := strings.ToLower( a.Email )
    if a.Seats>1 { return fmt.Sprintf("%s (%d seats)",account_email,a.Seats) }


    return account_email
}
```

And what `gofmt` does to it:

```text
$ gofmt -d describe.go
diff describe.go.orig describe.go
--- describe.go.orig
+++ describe.go
@@ -1,20 +1,21 @@
 package accounts
 
 import (
-	"strings"
 	"fmt"
+	"strings"
 )
 
 type Account struct {
-    ID string
-    Email string // where invoices go
-    Seats int // billed per seat
+	ID    string
+	Email string // where invoices go
+	Seats int    // billed per seat
 }
 
 func describe(a Account) string {
-    account_email := strings.ToLower( a.Email )
-    if a.Seats>1 { return fmt.Sprintf("%s (%d seats)",account_email,a.Seats) }
-
-
-    return account_email
+	account_email := strings.ToLower(a.Email)
+	if a.Seats > 1 {
+		return fmt.Sprintf("%s (%d seats)", account_email, a.Seats)
+	}
+
+	return account_email
 }
```

What it decided: tabs for indentation, field names and comments aligned in columns, spaces around binary operators, one statement per line inside braces, runs of blank lines collapsed to one, and imports sorted within their group. What it left alone is just as instructive. `account_email` survived: `gofmt` never renames anything. It does not wrap long lines; Go has no line-length limit, and Go Code Review Comments, "Line Length", advises breaking lines "because of the semantics of what you're writing… and not because of the length of the line." It does not add or remove imports (`goimports` does, as a superset of `gofmt`), and it does not split one group of imports into the standard-library group and the rest.

One thing `gofmt` cannot fix because it cannot parse it. Go's grammar inserts a semicolon at the end of a line that ends in an identifier or a closing parenthesis, so an opening brace on its own line is a syntax error, not a style:

```go fails
package main

func main()
{
}
```

```text
./main.go:4:1: syntax error: unexpected semicolon or newline before {
```

In practice few people run `gofmt` by hand: Go editor integrations commonly format on save, and CI rejects any file where `gofmt -l` prints a name. The debate a Python team has about Black's line length, or whether to adopt Black at all, does not exist in Go.

## Tools enforce the conventions

Go's conventions survive because tools check them, not because reviewers remember them. Three layers matter in this lesson; the track's module on testing and tooling covers them in depth, along with golangci-lint and CI.

**`go vet`** ships with Go and reports code that compiles but is almost certainly wrong. `go test` runs a subset of it automatically. A Python habit it catches on day one:

```go
package main

import "fmt"

func main() {
	total := 3597600
	fmt.Println("revenue: %d cents", total)
}
```

```text
$ go vet .
main.go:7:2: fmt.Println call has possible Printf formatting directive %d
$ go run .
revenue: %d cents 3597600
```

**staticcheck** goes further, in groups: `SA` checks for bugs, `S` for simplifications, `ST` for style. Its defaults include ST1005 (error strings) and ST1006 (receiver names). The naming checks a team turns on deliberately are ST1003 (underscores and initialisms, the source of most findings on the port) and ST1016 (consistent receiver names), both off by default. The exercises in this track run `go vet` and staticcheck's defaults on your file and name any extra check in the prompt.

**Review** catches the rest; the reviewer's list near the end of this lesson is what it looks for. No tool flags a `Get` prefix, an interface with one implementation, or a panic used for control flow, which is why both exercises below use rules that forbid them.

## What the community settled on, and where it still argues

Settled, with no serious dissent: `gofmt` (Google's guide makes it a presubmit check), `MixedCaps` and initialisms, short receiver names, errors as returned values, no `Get` prefix. Three questions are still argued in code review, and you will meet all three.

**Functional helpers.** Since generics arrived in Go 1.18, `Map`/`Filter`/`Reduce` libraries have appeared, `samber/lo` the best known, and some teams use them throughout. The Go team added `slices` and `maps` (1.21) and iterators (1.23), and still left `Map` and `Filter` out of the standard library. The case for helpers is that they name the operation. The case against is the one measured above, plus the dialect cost: every reader must know the library. This course's position: write the loop. Use a standard-library function when one names exactly the operation (`slices.ContainsFunc`, `slices.SortFunc`, `maps.Keys`). Adopt a helper library only as a team decision, never one file at a time.

**Getters versus exported fields.** Effective Go permits getters; Google's guide only constrains their names. Some teams keep every field unexported "in case". This course's position: export plain data, and add a method when the type has an invariant to keep (a field that must stay consistent with another, a mutex that must be held). [Composition over inheritance](/learn/go/the-go-way/composition-over-inheritance) owns this question.

**Panic inside a package.** Effective Go's "Recover" section shows a parser that panics internally and recovers at its exported `Compile`, and calls this a good pattern provided it is "used only within a package": the parser "does not expose panics to its client." So the line is not "never panic"; it is "never let a panic cross your API". The port's `Get` fails that test, because it is exported. This course's position: use the internal pattern only for deep recursion (a parser, a tree walker) where threading errors through every level would bury the logic, and recover only your own panic type, re-panicking anything else, as Effective Go's example does.

## When to break the rule

- **Programmer errors and start-up.** Panicking is right when the program cannot sensibly continue: an impossible state, or set-up that fails at initialisation. Google's decisions, "Must functions": helpers named `MustXYZ` that panic "should only be called early on program startup, not on things like user input". `regexp.MustCompile` on a constant pattern is the standard example.
- **An interface that is the product.** A package whose whole point is a contract several implementations share (`io.Writer`, `hash.Hash`, a plugin interface) declares it on the producer side. [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) draws that line.
- **A long name in a large scope.** The short-name rules are about scope. A package-level variable, or a local used forty lines from where it was declared, should say what it holds.
- **A helper used in many places.** When the same four-line loop appears in ten call sites and the operation has a name, a function is clearer. Prefer the standard library's, then a well-named unexported helper beside its callers, never a `utils` package.

## How it fails in production

**A panic in a goroutine takes the process down.** Symptom: the service restarts with `panic: … [recovered, repanicked]` or `goroutine N [running]` in the crash log, under a code path that had a `recover`. Diagnosis: the stack trace's `created by` line names a goroutine started below the `recover`; the panic and the handler were in different goroutines. Fix: return errors from the work and collect them in the caller (the first exercise). If a goroutine must survive a panic it does not control, put the `recover` inside that goroutine, as `net/http` does for each handler.

**The abstract method nobody overrode.** Symptom: a new account type ships, and the monthly invoice job panics with `not implemented` on its first run, weeks later. Diagnosis: the stack points at the base type's method, promoted through embedding. Fix: if the variants differ only in data, make the variation a field; if they differ in behaviour, drop the base type's method so that the compiler requires every implementation to define it.

**A pipeline in a hot path.** Symptom: CPU profiles show `runtime.mallocgc` and garbage-collector workers near the top for an endpoint that only sums numbers. Diagnosis: `-benchmem` on the function shows allocations on every call, with bytes per call that grow with the input: intermediate slices. Measured above, 19 allocations and a factor of seven in time for 1,000 items. Fix: the loop.

## The rest of this module, one move at a time

The rewrite leans on four more conventions, and each has its own lesson:

- **Zero values.** `ActiveEmails` starts from `var emails []string`, a nil slice, and appends to it without `make`. Why that works, what a nil slice encodes to in JSON, and what `append` does to memory a caller still holds: [Zero values and composite types](/learn/go/the-go-way/zero-values-and-composite-types).
- **Receivers and interfaces.** `MonthlyFeeCents` has a pointer receiver though it only reads. Why, and how a consumer declares the interface it needs: [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces).
- **Composition.** The port's embedded `BaseAccount` is not a base class. What embedding promotes, when a constructor like `NewStore` is needed and when the zero value is enough, and functional options: [Composition over inheritance](/learn/go/the-go-way/composition-over-inheritance).
- **Packages.** `accounts.Store` and no `utils`. How to name and cut packages, what `internal/` is for, and how to avoid import cycles: [Packages and naming](/learn/go/the-go-way/packages-and-naming).

## What a reviewer flags

- **`panic` for an expected failure** (not found, invalid input). Fix: return an `error`; reserve panics for programmer errors and start-up.
- **A `recover` that does not check what it caught.** It turns a nil-map write into "not found". Fix: return errors; if a recover must stay, re-panic anything that is not your own type.
- **An interface beside its only implementation, returned by the constructor.** Fix: return the concrete type; let consumers declare what they call.
- **A base struct embedded to imitate inheritance, with "abstract" methods that panic.** Fix: data as fields, behaviour as a small interface.
- **`GetX`/`SetX` pairs around fields with no invariant.** Fix: export the field; name any real accessor for the noun.
- **A `Map`/`Filter` chain or a `utils` package.** Fix: a loop, or a standard-library function that names the operation.
- **`this`/`self` receivers, `snake_case`, `Id`/`Url`/`Http`.** Fix: short receivers, MixedCaps, initialisms in one case; turn on ST1003 and ST1016 so the tool says it next time.
- **`fmt.Println` with a format verb, or any `go vet` finding.** Fix: `Printf`, and vet in CI.

## Exercises

```exercise
id: panics-do-not-cross-goroutines
title: "Fix it: a panic is not an exception"
prompt: |
  `Directory` was ported from Python. A failed lookup raises (here,
  panics), and one deferred `catch` at the top of each public method turns
  the panic back into an error, the way a `try`/`except` wraps a block.
  `Email` works. `Emails`, which looks accounts up concurrently, takes the
  whole test process down the moment one ID is unknown: run the tests and
  read the panic.

  Make failures ordinary values. Each lookup's error should travel back to
  `Emails` as a returned value, and `Emails` must return the error of the
  first failing ID in `ids` order (not the first to fail in time), while
  still running the lookups concurrently.

  Done when the tests pass. This exercise forbids `panic(` and `recover(`
  in your file: a recover inside each goroutine would stop the crash, but
  it would keep the shape that caused it.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"sync"
    )

    // ErrNotFound is what a lookup returns, wrapped, for an unknown ID.
    var ErrNotFound = errors.New("not found")

    // An Account is what the directory service knows about a customer.
    type Account struct {
    	ID    string
    	Email string
    }

    // A Directory looks accounts up in a remote service.
    type Directory struct {
    	// Lookup fetches one account. In production it is a network call.
    	Lookup func(id string) (Account, error)
    }

    // mustLookup turns a failed lookup into a panic, so that one deferred
    // catch can handle every failure, the way a Python caller wraps a block
    // in try/except.
    func (d *Directory) mustLookup(id string) Account {
    	a, err := d.Lookup(id)
    	if err != nil {
    		panic(err)
    	}
    	return a
    }

    // catch recovers a panic raised by mustLookup and stores it in *err.
    func catch(err *error) {
    	if r := recover(); r != nil {
    		e, ok := r.(error)
    		if !ok {
    			panic(r)
    		}
    		*err = e
    	}
    }

    // Email returns the email address of the account with the given ID.
    func (d *Directory) Email(id string) (email string, err error) {
    	defer catch(&err)
    	return d.mustLookup(id).Email, nil
    }

    // Emails returns the email addresses of the accounts in ids, in the same
    // order, looking them up concurrently. If any lookup fails, it returns nil
    // and the error of the first ID in ids whose lookup failed.
    func (d *Directory) Emails(ids []string) (emails []string, err error) {
    	defer catch(&err)
    	emails = make([]string, len(ids))
    	var wg sync.WaitGroup
    	for i, id := range ids {
    		wg.Go(func() {
    			emails[i] = d.mustLookup(id).Email
    		})
    	}
    	wg.Wait()
    	return emails, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"slices"
    	"strings"
    	"testing"
    	"testing/synctest"
    	"time"
    )

    // Each test runs in a synctest bubble, so the lookups' delays are simulated.

    // directory returns a Directory whose lookups take the given (simulated)
    // time, 100ms by default, and fail with ErrNotFound for an unknown ID.
    func directory(delay map[string]time.Duration) *Directory {
    	emails := map[string]string{"a1": "ana@example.com", "b2": "bo@example.com", "c3": "cy@example.com"}
    	return &Directory{Lookup: func(id string) (Account, error) {
    		d, ok := delay[id]
    		if !ok {
    			d = 100 * time.Millisecond
    		}
    		time.Sleep(d)
    		email, ok := emails[id]
    		if !ok {
    			return Account{}, fmt.Errorf("account %q: %w", id, ErrNotFound)
    		}
    		return Account{ID: id, Email: email}, nil
    	}}
    }

    func TestEmailFindsAnAccount(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		got, err := directory(nil).Email("b2")
    		if got != "bo@example.com" || err != nil {
    			t.Errorf("Email(%q) = %q, %v; want %q, nil", "b2", got, err, "bo@example.com")
    		}
    	})
    }

    func TestEmailReportsAMissingAccount(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		got, err := directory(nil).Email("zz")
    		if got != "" || !errors.Is(err, ErrNotFound) {
    			t.Errorf("Email(%q) = %q, %v; want \"\" and an error wrapping ErrNotFound", "zz", got, err)
    		}
    	})
    }

    func TestEmailsKeepsTheOrderOfIDs(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ids := []string{"c3", "a1", "b2"}
    		got, err := directory(nil).Emails(ids)
    		want := []string{"cy@example.com", "ana@example.com", "bo@example.com"}
    		if !slices.Equal(got, want) || err != nil {
    			t.Errorf("Emails(%q) = %q, %v; want %q, nil", ids, got, err, want)
    		}
    	})
    }

    func TestEmailsLooksAccountsUpConcurrently(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		start := time.Now()
    		if _, err := directory(nil).Emails([]string{"a1", "b2", "c3"}); err != nil {
    			t.Fatalf("Emails: %v", err)
    		}
    		if took := time.Since(start); took != 100*time.Millisecond {
    			t.Errorf("three 100ms lookups took %v; want 100ms, all at once", took)
    		}
    	})
    }

    func TestEmailsReportsAMissingAccountAsAnError(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		ids := []string{"a1", "zz", "b2"}
    		got, err := directory(nil).Emails(ids)
    		if got != nil || !errors.Is(err, ErrNotFound) {
    			t.Errorf("Emails(%q) = %q, %v; want nil and an error wrapping ErrNotFound", ids, got, err)
    		}
    	})
    }

    func TestEmailsReportsTheFirstFailingIDInOrder(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		// gone-2 fails first in time; gone-1 comes first in ids.
    		ids := []string{"a1", "gone-1", "gone-2"}
    		_, err := directory(map[string]time.Duration{"gone-1": 300 * time.Millisecond}).Emails(ids)
    		if err == nil || !strings.Contains(err.Error(), "gone-1") {
    			t.Errorf("Emails(%q) error = %v; want the error for %q, the first failing ID in ids", ids, err, "gone-1")
    		}
    	})
    }

    func TestEmailsOfNoIDs(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		got, err := directory(nil).Emails(nil)
    		if len(got) != 0 || err != nil {
    			t.Errorf("Emails(nil) = %q, %v; want no emails and no error", got, err)
    		}
    	})
    }
forbid:
  - pattern: '\bpanic\('
    message: "A lookup that fails is an expected outcome, not a crash: return its error instead of panicking."
  - pattern: '\brecover\('
    message: "recover only works in the goroutine that panicked, and it hides the failure from the signature. Return errors and the recover has nothing to do."
hints:
  - "Run the tests first and read the stack trace: which goroutine panicked, and which goroutine is the deferred catch in?"
  - "Give every goroutine somewhere to put its error, the way it already has somewhere to put its email: a slice with one slot per ID."
  - "After the WaitGroup's Wait, walk the errors in ids order and return the first one that is not nil."
```

```exercise
id: order-totals-the-go-way
title: "Make it idiomatic: an order parser ported from Python"
prompt: |
  This order parser is a faithful port of a Python module, and every test
  passes. Its shape is the one this lesson takes apart: an interface with
  one implementation declared beside it, accessor methods with a `Get`
  prefix around fields nobody else can see, a constructor that panics on
  bad input and a deferred `recover` that turns the panic back into an
  error, generic `Map`/`MapIndexed`/`Sum` helpers standing in for
  comprehensions, `self` receivers and `snake_case` names.

  Rewrite it the way a Go reviewer expects. Parsing a line returns the
  item and an error, and the caller checks it; the code reads the item's
  fields directly; the helpers become plain loops; names follow Go's
  conventions. Keep `ParseError`, `TotalCents` and `Quantities` as they are:
  the tests use them.

  Done when the tests still pass and the checks are quiet. Besides
  `go vet` and staticcheck's defaults, this exercise turns on staticcheck's
  ST1003 (underscores and initialisms in names), and forbids, in your file:
  `panic(` and `recover(`; any method or function whose name starts with
  `Get`; any interface type; any function with type parameters; and any
  method whose body only returns a field.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"fmt"
    	"strconv"
    	"strings"
    )

    // ParseError reports a line of an order export that could not be read.
    type ParseError struct {
    	Line   int // 1-based, not counting the header
    	Reason string
    }

    func (e *ParseError) Error() string {
    	return fmt.Sprintf("line %d: %s", e.Line, e.Reason)
    }

    // LineItemInterface is what the rest of the package needs from a line item.
    type LineItemInterface interface {
    	GetSku() string
    	GetQuantity() int
    	GetSubtotalCents() int
    }

    type lineItem struct {
    	sku        string
    	quantity   int
    	priceCents int
    }

    func (self *lineItem) GetSku() string        { return self.sku }
    func (self *lineItem) GetQuantity() int      { return self.quantity }
    func (self *lineItem) GetSubtotalCents() int { return self.quantity * self.priceCents }

    // newLineItem parses "sku,quantity,price_cents". Like a Python constructor
    // raising ValueError, it panics with a *ParseError on bad input.
    func newLineItem(line_no int, line string) LineItemInterface {
    	fields := strings.Split(line, ",")
    	if len(fields) != 3 {
    		panic(&ParseError{line_no, fmt.Sprintf("want 3 fields, got %d", len(fields))})
    	}
    	quantity, err := strconv.Atoi(strings.TrimSpace(fields[1]))
    	if err != nil || quantity <= 0 {
    		panic(&ParseError{line_no, fmt.Sprintf("bad quantity %q", fields[1])})
    	}
    	price_cents, err := strconv.Atoi(strings.TrimSpace(fields[2]))
    	if err != nil || price_cents < 0 {
    		panic(&ParseError{line_no, fmt.Sprintf("bad price %q", fields[2])})
    	}
    	return &lineItem{sku: strings.TrimSpace(fields[0]), quantity: quantity, priceCents: price_cents}
    }

    // parseAll is the try/except around the whole import.
    func parseAll(lines []string) (items []LineItemInterface, err error) {
    	defer func() {
    		if r := recover(); r != nil {
    			pe, ok := r.(*ParseError)
    			if !ok {
    				panic(r)
    			}
    			err = pe
    		}
    	}()
    	return MapIndexed(lines, func(i int, line string) LineItemInterface { return newLineItem(i+1, line) }), nil
    }

    // TotalCents returns what an order costs, given its export's lines without
    // the header.
    func TotalCents(lines []string) (int, error) {
    	items, err := parseAll(lines)
    	if err != nil {
    		return 0, err
    	}
    	return Sum(Map(items, LineItemInterface.GetSubtotalCents)), nil
    }

    // Quantities returns how many of each SKU an order contains.
    func Quantities(lines []string) (map[string]int, error) {
    	items, err := parseAll(lines)
    	if err != nil {
    		return nil, err
    	}
    	quantities := map[string]int{}
    	for _, item := range items {
    		quantities[item.GetSku()] += item.GetQuantity()
    	}
    	return quantities, nil
    }

    // The port's helpers, which every caller above goes through.

    func Map[T, U any](xs []T, f func(T) U) []U {
    	return MapIndexed(xs, func(_ int, x T) U { return f(x) })
    }

    func MapIndexed[T, U any](xs []T, f func(int, T) U) []U {
    	out := make([]U, len(xs))
    	for i, x := range xs {
    		out[i] = f(i, x)
    	}
    	return out
    }

    func Sum(xs []int) int {
    	total := 0
    	for _, x := range xs {
    		total += x
    	}
    	return total
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"maps"
    	"testing"
    )

    var order = []string{
    	"KB-01, 2, 4999",
    	"MS-07, 1, 2599",
    	"KB-01, 1, 4999",
    }

    func TestTotalOfAnOrder(t *testing.T) {
    	got, err := TotalCents(order)
    	if want := 3*4999 + 2599; got != want || err != nil {
    		t.Errorf("TotalCents(order) = %d, %v; want %d, nil", got, err, want)
    	}
    }

    func TestTotalOfAnEmptyOrderIsZero(t *testing.T) {
    	got, err := TotalCents(nil)
    	if got != 0 || err != nil {
    		t.Errorf("TotalCents(nil) = %d, %v; want 0, nil", got, err)
    	}
    }

    func TestQuantitiesAddUpRepeatedSKUs(t *testing.T) {
    	got, err := Quantities(order)
    	want := map[string]int{"KB-01": 3, "MS-07": 1}
    	if !maps.Equal(got, want) || err != nil {
    		t.Errorf("Quantities(order) = %v, %v; want %v, nil", got, err, want)
    	}
    }

    // parseError checks that err is a *ParseError for the given line and reason.
    func parseError(t *testing.T, call string, err error, line int, reason string) {
    	t.Helper()
    	var pe *ParseError
    	if !errors.As(err, &pe) {
    		t.Fatalf("%s error = %v; want a *ParseError", call, err)
    	}
    	if pe.Line != line || pe.Reason != reason {
    		t.Errorf("%s error = %q; want line %d, reason %q", call, err, line, reason)
    	}
    }

    func TestTotalReportsTheLineOfABadQuantity(t *testing.T) {
    	_, err := TotalCents([]string{"KB-01, 2, 4999", "MS-07, two, 2599"})
    	parseError(t, "TotalCents", err, 2, `bad quantity " two"`)
    }

    func TestTotalReportsAMissingField(t *testing.T) {
    	_, err := TotalCents([]string{"KB-01, 4999"})
    	parseError(t, "TotalCents", err, 1, "want 3 fields, got 2")
    }

    func TestQuantitiesReportANegativePrice(t *testing.T) {
    	got, err := Quantities([]string{"KB-01, 1, 4999", "KB-01, 1, 4999", "MS-07, 1, -5"})
    	if got != nil {
    		t.Errorf("Quantities returned %v with an error; want nil", got)
    	}
    	parseError(t, "Quantities", err, 3, `bad price " -5"`)
    }

    func TestParseErrorMessage(t *testing.T) {
    	_, err := TotalCents([]string{"KB-01, 0, 4999"})
    	if want := `line 1: bad quantity " 0"`; err == nil || err.Error() != want {
    		t.Errorf("TotalCents error = %v; want %q", err, want)
    	}
    }
lints: [ST1003]
forbid:
  - pattern: '\bpanic\('
    message: "A malformed line is an expected input, not a crash: return a *ParseError as an error value."
  - pattern: '\brecover\('
    message: "With errors returned, there is nothing to recover. Check each error where it is returned."
  - pattern: '\bGet[A-Z]\w*\('
    message: "Go does not prefix accessors with Get (Effective Go, \"Getters\"). Here the fields are in the same package: read them."
  - pattern: '\binterface\s*\{'
    message: "An interface with one implementation, declared beside it, abstracts nothing: use the struct."
  - pattern: 'func\s+\w+\['
    message: "A generic Map or Sum for one call site is the utils habit: write the loop."
  - pattern: 'func\s*\([^)]*\)\s*\w+\(\)\s*\w+\s*\{\s*return\s+\w+\.\w+\s*\}'
    message: "A method that only returns a field is an accessor nobody needs inside the package: read the field."
hints:
  - "Start with the parser: give it the signature `func parseLine(n int, line string) (lineItem, error)` and return the *ParseError instead of panicking. The deferred recover in parseAll then has nothing to catch; replace it with a loop that returns the first error."
  - "Once parseAll returns []lineItem, the interface has no users. Delete it and its methods, and read `it.sku`, `it.quantity` and `it.priceCents` directly."
  - "TotalCents is a three-line loop; the helpers can go. Then let staticcheck tell you which names still have underscores."
```

## Senior signals

- You can say what a port's review will flag before it is opened: panics across an API, interfaces with one implementation, accessor pairs, helper chains, `this` receivers, and you know which of those a tool catches and which only a reviewer does.
- You argue for a convention from its mechanism (a panic cannot cross a goroutine; a consumer-side interface needs no coordination) rather than from "it's idiomatic".
- You ask "is this variation data or behaviour?" before reaching for an interface, and make it a field when it is data.
- You know where the rules live (Effective Go, Go Code Review Comments, Google's guide) and which disagree (getters, helpers, internal panics), and you state the team's position instead of relitigating it per review.
- You treat `gofmt`, `go vet` and a chosen set of staticcheck checks as non-negotiable in CI, so review time goes to design.
- You measure before claiming a cost: the panic path was not slower, the helper chain was seven times slower and allocated nineteen times per call.

## Check yourself

```quiz
- q: |-
    A refactor wrapped a map write in a catch-all `recover` "to be safe". What does this program print?

    ```go
    func setPlan(plans map[string]string, id, plan string) (err error) {
    	defer func() {
    		if recover() != nil {
    			err = fmt.Errorf("account %s not found", id)
    		}
    	}()
    	plans[id] = plan
    	return nil
    }

    func main() {
    	var plans map[string]string
    	fmt.Println(setPlan(plans, "acct-1", "team"))
    }
    ```
  options: ["It panics with `assignment to entry in nil map`", "It does not compile: `plans` is never initialised", "`account acct-1 not found`, from the recovered panic", "`<nil>`, because the write to the map succeeds"]
  answer: 2
  explanation: >-
    Writing to a nil map panics at run time, the deferred function's recover catches that panic, and it reports it as "not found" without looking at what it caught. The real bug (a map nobody made) is hidden behind a plausible error. Returning errors removes the need for the recover; a recover that must stay should check the type of what it caught and re-panic anything else.
- q: |-
    What happens when you build and run this, and what does `go vet` say?

    ```go
    total := 3597600
    fmt.Println("revenue: %d cents", total)
    ```
  options: ["It prints `revenue: 3597600 cents`; vet is silent", "It panics at run time on the unknown verb", "It prints `revenue: %d cents 3597600`; vet flags the call", "It fails to compile: Println takes no format string"]
  answer: 2
  explanation: >-
    Println does not interpret verbs: it prints its arguments separated by spaces, so the %d appears literally. The program compiles and runs, which is why go vet exists: its printf check reports "fmt.Println call has possible Printf formatting directive %d". The fix is Printf (with a newline) or Println with the value in place of the verb.
- q: |-
    Reviewing a new package, which change does a Go reviewer ask for?

    ```go
    // UserStore is declared here so that callers can mock it.
    type UserStore interface {
    	GetUser(id string) (*User, error)
    }

    type userStore struct{ db *sql.DB }

    func NewUserStore(db *sql.DB) UserStore {
    	return &userStore{db: db}
    }
    ```
  options: ["Add an exported mock implementation beside the interface", "Rename the interface to `IUserStore` so its role is visible", "Export `UserStore` as a struct, return it, and name the method `User`", "Make `GetUser` panic on a missing row, so callers need no check"]
  answer: 2
  explanation: >-
    Go Code Review Comments, "Interfaces": interfaces belong in the package that uses them, should not be defined on the implementor side for mocking, and the implementing package should return a concrete type. A consumer that needs a fake declares the one method it calls; the concrete type satisfies it implicitly. The Get prefix goes too (Effective Go, "Getters"). Neither a naming prefix nor a mock beside the interface fixes where it lives, and a panic moves an expected outcome out of the signature.
- q: >-
    Which of these does gofmt change in a file?
  options: ["A 140-column function call, by wrapping it onto two lines", "A local variable named `account_email`, to `accountEmail`", "A `{` on the line after `func main()`, by moving it up", "The order of the imports inside one parenthesised group"]
  answer: 3
  explanation: >-
    gofmt sorts imports within a group, along with indentation, alignment and spacing. It never renames (staticcheck's ST1003 reports the underscore), Go has no line-length limit so it does not wrap, and a brace on its own line is a syntax error: automatic semicolon insertion ends the line after the parenthesis, so gofmt cannot parse the file to reformat it.
- q: >-
    Which method declaration would pass a Go review unchanged, in a package named `accounts`?
  options: ["`func (s *Store) Account(id string) (*Account, error)`", "`func (s *AccountStore) Account(id string) (*Account, error)`", "`func (s *Store) GetAccount(accountId string) (*Account, error)`", "`func (this *Store) Account(id string) (*Account, error)`"]
  answer: 0
  explanation: >-
    The receiver is a short abbreviation of the type (Go Code Review Comments, "Receiver Names", not this or self), the accessor is named for the noun without Get, the parameter is short and would be accountID, not accountId, if it were long (Initialisms), and the type does not repeat the package name: callers read accounts.Store, so accounts.AccountStore stutters.
```
