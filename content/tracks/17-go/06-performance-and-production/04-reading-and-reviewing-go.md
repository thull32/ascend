---
slug: reading-and-reviewing-go
title: "Reading and reviewing Go: a checklist from the canon, a worked review, and a large codebase"
description: A 34-item Go review checklist drawn from Go Code Review Comments and Google's style guide, each item traced to its canon section, the lesson that teaches it and the tool that already enforces it; a real change reviewed comment by comment, from the race that matters to the nits a linter should have said; reading a large unfamiliar Go codebase with go list, go doc and gopls; and what to do when a team's style differs from the canon.
minutes: 45
difficulty: hard
tags: [go, golang, code-review, style-guide, staticcheck, go-vet, golangci-lint, gopls, reading-code, idioms]
---
Here is a change from an engineer in their first month of Go: an endpoint that redeems a discount code, the store method behind it, and a test. It compiles and its test passes. Before a human reads it, run the three tools a Go team usually has in CI over it (Go 1.27.5, staticcheck 2026.2.2, golangci-lint 2.16.0 with its default linters):

```text
$ golangci-lint run --output.text.print-issued-lines=false ./...
handler.go:18:32: Error return value of `(*encoding/json.Decoder).Decode` is not checked (errcheck)
handler.go:28:14: Error return value is not checked (errcheck)
handler_test.go:17:9: copylocks: GetCode passes lock by value: example.com/shop/redeem.fakeStore contains sync.Mutex (govet)
handler_test.go:23:9: copylocks: Redeem passes lock by value: example.com/shop/redeem.fakeStore contains sync.Mutex (govet)
handler_test.go:32:23: copylocks: literal copies lock value from store: example.com/shop/redeem.fakeStore contains sync.Mutex (govet)
store.go:31:7: ST1006: receiver name should be a reflection of its identity; don't use generic names such as "this" or "self" (staticcheck)
store.go:35:15: ST1005: error strings should not be capitalized (staticcheck)
store.go:40:7: ST1006: receiver name should be a reflection of its identity; don't use generic names such as "this" or "self" (staticcheck)
store.go:46:10: ST1005: error strings should not end with punctuation or newlines (staticcheck)
9 issues:
* errcheck: 2
* govet: 3
* staticcheck: 4
```

A reviewer who reads diffs the way they read Python, top to bottom, commenting on what catches the eye, writes roughly this list: rename `self`, lowercase the error strings, `userId` should be `userID`, check the `Decode` error. All correct. All but the last are things a tool already printed. And the review misses what will hurt: two customers redeeming a single-use code at the same moment both succeed; an unknown code answers 500 with a SQL error in the body instead of 404; a background goroutine nobody owns; a test that passes because it sleeps, and fails under `-race`. No linter sees any of those.

This lesson is the one the track has been preparing for: reviewing Go the way its maintainers do, and reading a large Go codebase you did not write. It has four parts. A checklist of 34 items, ordered the way a reviewer's attention should move, each traced to the canon and to the lesson of this track that teaches it, so the checklist doubles as the track's index. That change, reviewed in full. How to find your way around a 180-package codebase in an afternoon. And what to do when your team's style and the canon disagree.

## How a Go reviewer spends attention

Go review differs from Python review because of what is already settled before a human looks. `gofmt` removed formatting as a topic: Go Code Review Comments opens with "Gofmt" and says almost all Go code in the wild uses it. `go vet` runs on every `go test`. Staticcheck and golangci-lint take most naming and error-string rules off the table. What is left for a person is what tools cannot see: who owns a goroutine, what an error means to its caller, whether two requests can interleave, whether an interface earns its place.

The canon is unusually well written down, in three layers:

- **Go Code Review Comments** (`https://go.dev/wiki/CodeReviewComments`): 31 sections, each a comment reviewers make often enough to want a link for. It calls itself "a laundry list of common style issues, not a comprehensive style guide".
- **Google's Go style guide** (`https://google.github.io/styleguide/go/`), in three documents: the *guide* (principles), the *decisions* (rules, with reasons), and the *best practices* (judgement, with alternatives). The guide orders its principles: clarity, simplicity, concision, maintainability, consistency. When two rules conflict, the earlier principle wins.
- **Effective Go** and the Go FAQ, which both of the above build on.

Read the order of the principles as a review order too. Correctness and clarity first, consistency last: a review that spends its comments on consistency has its priorities upside down. The senior-craft lesson [Code review as mentorship](/learn/senior-craft/technical-leadership/code-review-as-mentorship) gives the general method: review in passes from design to nits, and label every comment (`blocking:`, `suggestion:`, `question:`, `nit:`, `praise:`). The checklist below is that method for Go.

## The checklist

Thirty-four items in six groups, in the order to look. Each row gives the rule, where the canon says it (CRC is Go Code Review Comments; GD, GBP and the guide are Google's decisions, best practices and guide pages, by section title), the lesson in this track that teaches it, and the tool that already reports it, if any. Items with a tool are items you should stop writing comments about: configure the tool, and review what it cannot see.

### 1. Correctness and lifetimes

| # | Rule | Canon | Taught in | Tool |
|---|---|---|---|---|
| 1 | Every error is checked; one discarded on purpose carries a comment saying why it cannot fail. | CRC "Handle Errors"; GD "Handle errors" | [Errors are values](/learn/go/errors-and-types/errors-are-values) | errcheck |
| 2 | An error is handled once: returned with context, or logged and dealt with, never both. | GBP "Logging errors" | [Errors are values](/learn/go/errors-and-types/errors-are-values), [Configuration, logging and observability](/learn/go/services-in-go/configuration-logging-and-observability) | none |
| 3 | `%w` where callers may inspect the cause, translation at the package's edge, and `errors.Is`/`errors.As` to inspect, never `==` or the message text. | GBP "Error structure", "Adding information to errors" | [Errors are values](/learn/go/errors-and-types/errors-are-values) | errorlint |
| 4 | Whether a result is valid is a second return value, not an in-band `-1` or `""`. | CRC "In-Band Errors"; GD "In-band errors" | [Errors are values](/learn/go/errors-and-types/errors-are-values) | none |
| 5 | Every goroutine has an owner, a way to stop and someone who waits; functions are synchronous unless they have a reason not to be. | CRC "Goroutine Lifetimes", "Synchronous Functions"; GD the same | [Goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) | none |
| 6 | `ctx` is the first parameter, comes from the caller, and is never stored in a struct. | CRC "Contexts"; GD "Contexts" | [Context and cancellation](/learn/go/concurrency/context-and-cancellation) | vet `lostcancel` (a dropped cancel); containedctx |
| 7 | Cleanup is deferred on the line after acquiring; a writer's `Close` error is checked. | Effective Go "Defer" | [Panics, defer and cleanup](/learn/go/errors-and-types/panics-defer-and-cleanup) | none |
| 8 | `panic` is for programmer errors; `recover` only at a boundary that can report. | CRC "Don't Panic"; GBP "When to panic" | [Panics, defer and cleanup](/learn/go/errors-and-types/panics-defer-and-cleanup) | none |
| 9 | No typed nil pointer returned as an `error`; no write to a map that may be nil. | GD "Returning errors"; Go FAQ "Why is my nil error value not equal to nil?" | [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces), [Zero values](/learn/go/the-go-way/zero-values-and-composite-types) | none |
| 10 | A value whose methods have pointer receivers (a mutex, a `bytes.Buffer`) is never copied. | CRC "Copying"; GD "Copying" | [Sharing memory safely](/learn/go/concurrency/sharing-memory-safely) | vet `copylocks` |

### 2. API shape

| # | Rule | Canon | Taught in | Tool |
|---|---|---|---|---|
| 11 | Accept interfaces, return concrete types. | GD "Interfaces"; GBP "Designing effective interfaces" | [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) | none |
| 12 | Interfaces are small, declared by the consumer, and written when a second implementation or a real seam exists, not "for mocking". | CRC "Interfaces"; GBP "Avoid unnecessary interfaces", "Interface ownership and visibility" | [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces), [Structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) | none |
| 13 | The zero value is useful; a nil slice is the empty slice; no API asks callers to tell nil from empty. | CRC "Declaring Empty Slices"; GD "Nil slices" | [Zero values and composite types](/learn/go/the-go-way/zero-values-and-composite-types) | none |
| 14 | Pointer receivers when a method mutates or the type holds a lock, one receiver kind per type, and no pointers to small values (`*string`, `*io.Reader`). | CRC "Receiver Type", "Pass Values"; GD "Receiver type", "Pass values" | [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) | vet `copylocks` (the lock case) |
| 15 | No `Get` prefix: nouns for what returns, verbs for what acts. | GD "Getters"; GBP "Naming conventions" | [Composition over inheritance](/learn/go/the-go-way/composition-over-inheritance) | none |
| 16 | A long or growing parameter list becomes an option struct (variadic options for a public API with many rarely used settings). | GBP "Option structure", "Variadic options" | [Composition over inheritance](/learn/go/the-go-way/composition-over-inheritance) | none |
| 17 | Libraries hold no mutable package-level state; dependencies are passed in. | GBP "Global state" | [Structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) | none |

### 3. Naming and packages

| # | Rule | Canon | Taught in | Tool |
|---|---|---|---|---|
| 18 | A package name is short, lowercase and says what the package provides: no `util`, `common`, `helpers`. | CRC "Package Names"; GD "Package names"; GBP "Util packages" | [Packages and naming](/learn/go/the-go-way/packages-and-naming) | none |
| 19 | Names do not repeat their package, receiver or type: `widget.New`, not `widget.NewWidget`; `users`, not `userSlice`. | GD "Repetition" | [Packages and naming](/learn/go/the-go-way/packages-and-naming) | none |
| 20 | Initialisms keep one case (`ID`, `URL`, `HTTP`); MixedCaps, never underscores. | CRC "Initialisms", "Mixed Caps"; GD "Initialisms" | [Packages and naming](/learn/go/the-go-way/packages-and-naming) | ST1003 (opt-in) |
| 21 | Receivers are one or two letters, the same on every method, never `this` or `self`. | CRC "Receiver Names"; GD "Receiver names" | [Methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) | ST1006; ST1016 (opt-in) |
| 22 | Error strings are lowercase with no final punctuation; error variables are `ErrX` or `errX`. | CRC "Error Strings"; GD "Error strings" | [Errors are values](/learn/go/errors-and-types/errors-are-values) | ST1005, ST1012 |
| 23 | A name's length grows with its scope, and type words stay out of it. | CRC "Variable Names"; GD "Variable names" | [From Python to Go](/learn/go/the-go-way/from-python-to-go) | none |

### 4. Clarity

| # | Rule | Canon | Taught in | Tool |
|---|---|---|---|---|
| 24 | The happy path runs down the left margin; no `else` after a branch that returns. | CRC "Indent Error Flow"; GD "Indent error flow" | [Errors are values](/learn/go/errors-and-types/errors-are-values) | revive `indent-error-flow` |
| 25 | Naked returns only in a function of a few lines; named results only where they document. | CRC "Named Result Parameters"; GD "Named result parameters" | this lesson's exercise | nakedret |
| 26 | The plain construct beats the clever one: a loop over a `Map`/`Filter` chain, a `map[string]bool` over a set library. | Guide "Simplicity", "Least mechanism" | [From Python to Go](/learn/go/the-go-way/from-python-to-go) | none |
| 27 | Every exported name has a doc comment that begins with the name; other comments say why, not what. | CRC "Doc Comments", "Comment Sentences"; GD "Doc comments"; guide "Clarity" | [Packages and naming](/learn/go/the-go-way/packages-and-naming) | ST1020–ST1022 (opt-in) |

### 5. Tests

| # | Rule | Canon | Taught in | Tool |
|---|---|---|---|---|
| 28 | Cases that share logic are a table, each row a named subtest that `-run` can select. | GD "Table-driven tests", "Subtest names" | [Table-driven tests](/learn/go/testing-and-tooling/table-driven-tests) | none |
| 29 | A failure reads `Func(input) = got, want want`, and the test keeps going with `t.Error`. | CRC "Useful Test Failures"; GD "Got before want", "Keep going" | [Table-driven tests](/learn/go/testing-and-tooling/table-driven-tests) | none |
| 30 | No home-made assertion helpers; `cmp.Diff` for structures; helpers call `t.Helper`; `t.Fatal` only on the test's goroutine. | GD "Assertion libraries", "Test helpers"; GBP "Don't call `t.Fatal` from separate goroutines" | [Table-driven tests](/learn/go/testing-and-tooling/table-driven-tests) | vet `testinggoroutine`; SA2002 |
| 31 | Fakes that fail the way the real thing fails, over scripted mocks; real transports (`httptest`) over hand-built clients. | GBP "Use real transports"; GD "Interfaces" | [Testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies) | none |

### 6. Concurrency and performance smells

| # | Rule | Canon | Taught in | Tool |
|---|---|---|---|---|
| 32 | No unbounded fan-out: a `go` statement per item of request data needs a limit. | GD "Goroutine lifetimes" | [errgroup and bounded parallelism](/learn/go/concurrency/errgroup-and-bounded-parallelism) | none |
| 33 | No `time.Sleep` to wait for, or poll, another goroutine: wait on a channel, a context or a `synctest` bubble. | CRC "Synchronous Functions" | [Context and cancellation](/learn/go/concurrency/context-and-cancellation), [Testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies) | none |
| 34 | No `sync.Pool`, `RWMutex`, preallocation or `unsafe` without a profile that asks for it. | Guide "Simplicity"; GBP "Size hints"; GD "Receiver type" | [Memory and the garbage collector](/learn/go/performance-and-production/memory-and-the-garbage-collector), [Sharing memory safely](/learn/go/concurrency/sharing-memory-safely), [Fuzzing, benchmarks and profiling](/learn/go/testing-and-tooling/fuzzing-benchmarks-and-profiling) | none |

The two remaining operational lessons feed the same review in a different way: a change that sets `GOMAXPROCS`, `GOMEMLIMIT` or a Dockerfile is reviewed against [the scheduler in production](/learn/go/performance-and-production/the-scheduler-in-production) and [shipping Go binaries](/learn/go/performance-and-production/shipping-go-binaries).

Two notes on the canon. Google's decisions page carries an editor's note asking not to call repetitive names "stutter"; it calls them "repetition", and so does row 19. And Google's guide is one company's rules for one codebase: the decisions page describes itself as "style decisions intended to unify and provide standard guidance" for the advice of Google's readability mentors, and where it differs from Go Code Review Comments (it forbids `import .` everywhere; CRC allows it in one test case), say which source you are applying.

## What the tools already say

| Tool | Runs | What it takes off a reviewer's plate |
|---|---|---|
| `gofmt` (or `goimports`) | every save, and CI | Layout, import grouping |
| `go vet` | every `go test`, by default | `copylocks`, `lostcancel`, `printf`, `testinggoroutine`, `waitgroup`, `structtag` and 30 other analysers |
| staticcheck defaults | CI | ST1005, ST1006, ST1012 among the style checks; the SA correctness checks (SA1029 string context keys, SA2002) |
| staticcheck opt-in | CI, by config | ST1003 initialisms, ST1016 receiver consistency, ST1020–ST1022 doc comment form |
| golangci-lint | CI | errcheck by default; errorlint, containedctx, nakedret, revive's `indent-error-flow` when enabled |

Staticcheck's default configuration is `"all"` minus SA9003, ST1000, ST1003, ST1016, ST1020, ST1021, ST1022 and ST1023, which is why naming and doc-comment rules are silent until you turn them on. On the opening change, enabling golangci-lint's `containedctx`, `errorlint` and `revive` linters raised the count from 9 to 20, and found two of the real problems: `found a struct that contains a context.Context field` and `comparing with == will fail on wrapped errors`. That is the case for turning them on in CI: every finding a tool makes is one a human does not have to type, argue about or miss.

Tools and canon sometimes disagree. errcheck reports `defer tx.Rollback()`, the idiom the databases lesson teaches, because `Rollback` returns an error; that error after a successful `Commit` is `sql.ErrTxDone`, by design. Most teams exclude it in the linter's configuration rather than litter code with `_ =`. Decide once, in config, not in every review. Staticcheck's per-line form of the same decision, `//lint:ignore SA1019 reason`, is worth a review question each time it appears: the reason must be in the comment, and a suppression without one is a finding hidden, not fixed. This platform's exercise judge goes further and treats any `//lint:ignore` in your file as a finding in itself, since an exercise is judged by its warnings.

## A worked review

Before reading the comments, review the change yourself: three files, 131 lines with their imports. Write down what you would block on, what you would suggest, and what is a nit. Then compare.

`store.go`:

```go
// CodeStore is the interface for the code store.
type CodeStore interface {
	GetCode(code string) (*Code, error)
	Redeem(code string, userId int64) error
}

type Code struct {
	Code    string
	MaxUses int
	Uses    int
}

type PostgresStore struct {
	db  *sql.DB
	ctx context.Context
}

func NewPostgresStore(db *sql.DB) CodeStore {
	return &PostgresStore{db: db, ctx: context.Background()}
}

func (self *PostgresStore) GetCode(code string) (*Code, error) {
	c := &Code{}
	err := self.db.QueryRowContext(self.ctx, `SELECT code, max_uses, uses FROM codes WHERE code = $1`, code).Scan(&c.Code, &c.MaxUses, &c.Uses)
	if err != nil {
		return nil, fmt.Errorf("Failed to get code: %v", err)
	}
	return c, nil
}

func (self *PostgresStore) Redeem(code string, userId int64) error {
	c, err := self.GetCode(code)
	if err != nil {
		return err
	}
	if c.Uses >= c.MaxUses {
		return errors.New("Code used up.")
	}
	_, err = self.db.ExecContext(self.ctx, `UPDATE codes SET uses = $1 WHERE code = $2`, c.Uses+1, code)
	if err != nil {
		return err
	}
	_, err = self.db.ExecContext(self.ctx, `INSERT INTO redemptions (code, user_id) VALUES ($1, $2)`, code, userId)
	return err
}
```

`handler.go`:

```go
type Handler struct {
	Store  CodeStore
	Notify func(code string, userId int64) error
}

func (h *Handler) RedeemHandler(w http.ResponseWriter, r *http.Request) {
	var req struct {
		UserId int64 `json:"user_id"`
	}
	json.NewDecoder(r.Body).Decode(&req)
	code := r.PathValue("code")
	err := h.Store.Redeem(code, req.UserId)
	if err == sql.ErrNoRows {
		http.Error(w, "no such code", http.StatusNotFound)
		return
	} else if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	} else {
		go h.Notify(code, req.UserId)
		w.WriteHeader(http.StatusNoContent)
	}
}
```

`handler_test.go`:

```go
type fakeStore struct {
	mu    sync.Mutex
	codes map[string]*Code
}

func (f fakeStore) GetCode(code string) (*Code, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.codes[code], nil
}

func (f fakeStore) Redeem(code string, userId int64) error {
	c, _ := f.GetCode(code)
	c.Uses++
	return nil
}

func TestRedeem(t *testing.T) {
	store := fakeStore{codes: map[string]*Code{"SPRING": {Code: "SPRING", MaxUses: 1}}}
	notified := false
	h := &Handler{Store: store, Notify: func(string, int64) error { notified = true; return nil }}
	req := httptest.NewRequest("POST", "/codes/SPRING/redeem", strings.NewReader(`{"user_id": 7}`))
	req.SetPathValue("code", "SPRING")
	rec := httptest.NewRecorder()
	h.RedeemHandler(rec, req)
	time.Sleep(100 * time.Millisecond) // wait for the notification
	assertEqual(t, 204, rec.Code)
	assertEqual(t, true, notified)
}
```

### The review, most important first

The comments go out in one batch, ordered by weight, each with the reason and the fix. The design comment comes first and alone in spirit: if the store changes shape, half the line comments disappear.

1. **`blocking:` store.go, `Redeem`: a single-use code can be redeemed twice.** "`GetCode`, the check and the `UPDATE` are three statements with no transaction. Two requests for the last use both read `uses = 0`, both pass the check, both write `uses = 1`, and both insert a redemption: two discounts, one use recorded. Make the check and the increment one statement, `UPDATE codes SET uses = uses + 1 WHERE code = $1 AND uses < max_uses`, in a transaction with the insert, and treat zero rows affected as a refusal. Postgres makes that safe at the default isolation level: its documentation (13.2.1, 'Read Committed Isolation Level') says the second updater waits for the first, then re-evaluates the `WHERE` clause against the updated row." No tool reports this, and no test with one goroutine can.
2. **`blocking:` handler.go and store.go: an unknown code answers 500, not 404.** "`GetCode` wraps with `%v`, which turns the error into text, and the handler compares with `==`; even `%w` would not survive `==`. So `sql.ErrNoRows` never matches, and 'used up' has no name at all. Give the package two sentinels, `ErrNotFound` and `ErrUsedUp`; translate `sql.ErrNoRows` in the store, since the handler should not know there is SQL underneath; and use `errors.Is` in the handler with 404 and 409." errorlint flagged half of this; the design is the other half.
3. **`blocking:` handler.go: our database errors go to the client.** "`http.Error(w, err.Error(), 500)` sends `Failed to get code: …` with whatever the driver says, table names included. Log the error with the code, and send a fixed message."
4. **`blocking:` handler.go: an invalid body redeems for user 0.** "The `Decode` error is dropped, so `{"user": 7}` or an empty body redeems the code for `UserId` 0. Check it, check that the ID is positive, cap the body with `http.MaxBytesReader`, and answer 400." errcheck printed the first half of this comment.
5. **`blocking:` handler.go: nobody owns the notification goroutine.** "`go h.Notify(...)` has no stop, no waiter and nowhere for its error to go: a failure is invisible, a panic in it ends the process, and a deploy cuts it off mid-send. It is also why the test needs `time.Sleep`. Since the redemption is already committed, call it synchronously with the request's context and log a failure; if it must not add latency, hand it to a worker the server owns and drains at shutdown."
6. **`blocking:` store.go: the store ignores the request's context.** "The context is fixed at construction (`context.Background()`), so a client that disconnects or a deadline that passes cannot stop these queries. Take `ctx` as the first parameter of `Redeem` and pass `r.Context()` from the handler. containedctx reports the field."
7. **`suggestion:` store.go: drop `CodeStore`.** "The interface sits beside its only implementation, the constructor returns it, and `GetCode` is in it only because the fake needs it. Return `*Store`; let the handler declare the one method it calls (`Redeem`), unexported, next to the handler. The test's fake then implements one method."
8. **`blocking:` handler_test.go: the test races, and cannot see bugs 1 to 5.** "`notified` is written by the handler's goroutine and read by the test; `go test -race` fails it (`race detected during execution of test`) despite the sleep. The fake never refuses, so the 404, 409 and 400 paths have no test. Once `Notify` is synchronous the sleep goes; make it a table of statuses with a fake that returns the store's sentinels. The value receivers on `fakeStore` copy its mutex: `go vet` says so three times."
9. **`suggestion:` handler_test.go: `assertEqual`.** "Want-before-got, `t.Fatalf` on the first mismatch, and no `t.Helper`, so a failure points at the helper. Plain `if rec.Code != tt.wantStatus { t.Errorf(...) }` says more."
10. **`nit:` naming and strings, all reported by staticcheck once ST1003 is on.** "`self` → `s` (ST1006); `userId` → `userID` (ST1003); error strings lowercase without a full stop and without 'Failed to' (ST1005; Google's best practices on stop words); `GetCode` → `Code`, or delete it (Google's 'Getters'); `Handler.RedeemHandler` repeats itself → `Handler.Redeem`; the `else` chain → early returns ('Indent Error Flow'). Rather than fix these by hand next time, let's turn on ST1003 and ST1016 in CI."
11. **`praise:`** "Using `r.PathValue` with a method pattern instead of parsing the path by hand: that is the Go 1.22 router doing its job."

More than a dozen problems, eleven comments. Six block because they are wrong in production, one blocks because it hides them from the tests, two are suggestions, and every nit is in a single comment, attributed to the tool that will say it next time.

### The change after review

`store.go`:

```go
// The ways a redemption can be refused.
var (
	ErrNotFound = errors.New("redeem: no such code")
	ErrUsedUp   = errors.New("redeem: code has no uses left")
)

// Store keeps discount codes and their redemptions in Postgres.
type Store struct {
	db *sql.DB
}

// NewStore returns a Store backed by db.
func NewStore(db *sql.DB) *Store {
	return &Store{db: db}
}

// Redeem records one use of code by userID. It returns ErrNotFound for an
// unknown code and ErrUsedUp when every use has been taken.
func (s *Store) Redeem(ctx context.Context, code string, userID int64) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("begin redemption of %q: %w", code, err)
	}
	defer tx.Rollback() // does nothing once Commit has succeeded

	// Check and take a use in one statement, so that two concurrent
	// redemptions cannot both see the last use as free.
	res, err := tx.ExecContext(ctx, `UPDATE codes SET uses = uses + 1 WHERE code = $1 AND uses < max_uses`, code)
	if err != nil {
		return fmt.Errorf("take a use of %q: %w", code, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("take a use of %q: %w", code, err)
	}
	if n == 0 {
		return refusal(ctx, tx, code)
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO redemptions (code, user_id) VALUES ($1, $2)`, code, userID); err != nil {
		return fmt.Errorf("record redemption of %q: %w", code, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit redemption of %q: %w", code, err)
	}
	return nil
}

// refusal says why no use of code could be taken.
func refusal(ctx context.Context, tx *sql.Tx, code string) error {
	var exists bool
	err := tx.QueryRowContext(ctx, `SELECT EXISTS (SELECT 1 FROM codes WHERE code = $1)`, code).Scan(&exists)
	switch {
	case err != nil:
		return fmt.Errorf("look up %q: %w", code, err)
	case !exists:
		return ErrNotFound
	default:
		return ErrUsedUp
	}
}
```

`handler.go`:

```go
// redeemer is the part of the Store that Handler uses.
type redeemer interface {
	Redeem(ctx context.Context, code string, userID int64) error
}

// Handler serves POST /codes/{code}/redeem.
type Handler struct {
	Codes  redeemer
	Notify func(ctx context.Context, code string, userID int64) error
	Log    *slog.Logger
}

// Redeem redeems the code in the path for the user in the body.
func (h *Handler) Redeem(w http.ResponseWriter, r *http.Request) {
	var req struct {
		UserID int64 `json:"user_id"`
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<10)).Decode(&req); err != nil || req.UserID <= 0 {
		http.Error(w, `body must be {"user_id": <positive integer>}`, http.StatusBadRequest)
		return
	}
	code := r.PathValue("code")
	switch err := h.Codes.Redeem(r.Context(), code, req.UserID); {
	case errors.Is(err, ErrNotFound):
		http.Error(w, "no such code", http.StatusNotFound)
		return
	case errors.Is(err, ErrUsedUp):
		http.Error(w, "code has no uses left", http.StatusConflict)
		return
	case err != nil:
		h.Log.ErrorContext(r.Context(), "redeem", "code", code, "err", err)
		http.Error(w, "internal error", http.StatusInternalServerError)
		return
	}
	// The use is committed: a failed notification is logged, not returned.
	if err := h.Notify(r.Context(), code, req.UserID); err != nil {
		h.Log.WarnContext(r.Context(), "notify redemption", "code", code, "err", err)
	}
	w.WriteHeader(http.StatusNoContent)
}
```

`handler_test.go`:

```go
// fakeCodes is an in-memory redeemer that refuses the way Store does.
type fakeCodes struct {
	mu   sync.Mutex
	left map[string]int // uses left, per code
}

func (f *fakeCodes) Redeem(_ context.Context, code string, _ int64) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	n, ok := f.left[code]
	switch {
	case !ok:
		return ErrNotFound
	case n == 0:
		return ErrUsedUp
	}
	f.left[code] = n - 1
	return nil
}

func TestRedeem(t *testing.T) {
	tests := []struct {
		name, code, body string
		wantStatus       int
		wantNotified     int
	}{
		{"redeems", "SPRING", `{"user_id": 7}`, http.StatusNoContent, 1},
		{"unknown-code", "WINTER", `{"user_id": 7}`, http.StatusNotFound, 0},
		{"used-up", "GONE", `{"user_id": 7}`, http.StatusConflict, 0},
		{"no-user", "SPRING", `{"user": 7}`, http.StatusBadRequest, 0},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var notified int
			h := &Handler{
				Codes:  &fakeCodes{left: map[string]int{"SPRING": 1, "GONE": 0}},
				Notify: func(context.Context, string, int64) error { notified++; return nil },
				Log:    slog.New(slog.DiscardHandler),
			}
			req := httptest.NewRequest(http.MethodPost, "/codes/"+tt.code+"/redeem", strings.NewReader(tt.body))
			req.SetPathValue("code", tt.code)
			rec := httptest.NewRecorder()
			h.Redeem(rec, req)
			if rec.Code != tt.wantStatus {
				t.Errorf("POST /codes/%s/redeem %s: status %d, want %d", tt.code, tt.body, rec.Code, tt.wantStatus)
			}
			if notified != tt.wantNotified {
				t.Errorf("POST /codes/%s/redeem %s: %d notifications, want %d", tt.code, tt.body, notified, tt.wantNotified)
			}
		})
	}
}
```

The revised change passes `go test -race`, `go vet`, `staticcheck -checks all`, and golangci-lint with the extra linters, apart from errcheck on the deferred `Rollback` discussed above. It is longer, 184 lines across the three files against 131, and every added line is a decision the first version left to chance. The store's concurrency is still not tested here: that needs the real Postgres, which the integration-test tag from the shipping lesson and [testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies) exist for. Saying so in the review is better than pretending the fake covers it.

## Reading a large Go codebase

Reviewing a change in a codebase you do not know means reading it first. Go makes that unusually fast, because the structure is in files the toolchain understands. Take golangci-lint as the example of a large codebase: it was on this machine for the previous section, and `go list ./... | wc -l` counts 183 packages, about 34,000 lines of non-test Go and 403 modules in its build list.

**Start at the edges.** `go.mod` names the module and its requirements (241 lines here), which tells you the world it lives in before you open a file. `cmd/` holds the binaries, one directory each; here there is one, `cmd/golangci-lint`, and its `main.go` is 80 lines that build a version record (with `-X`-settable variables and a `debug.ReadBuildInfo` fallback, the two techniques of [shipping Go binaries](/learn/go/performance-and-production/shipping-go-binaries)) and call `commands.Execute`. In a service, `main` and `run` are where every dependency is constructed and wired, as [structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection) teaches, so the wiring is a map of the system.

**Ask the toolchain, not the file tree.** `go list` answers structural questions precisely:

```text
$ go list -deps ./cmd/golangci-lint | wc -l
1232
$ go list -deps -f '{{if not .Standard}}{{.ImportPath}}{{end}}' ./cmd/golangci-lint | wc -l
956
$ go list -f '{{.ImportPath}}: {{len .GoFiles}} files, {{len .Imports}} imports' ./pkg/commands ./pkg/lint ./pkg/goformatters
github.com/golangci/golangci-lint/v2/pkg/commands: 15 files, 55 imports
github.com/golangci/golangci-lint/v2/pkg/lint: 3 files, 28 imports
github.com/golangci/golangci-lint/v2/pkg/goformatters: 3 files, 18 imports
```

`go list -json=ImportPath,Name,GoFiles,Imports ./pkg/goformatters` gives the same as data for a script. `go doc` prints a package's exported surface without the bodies, which is the fastest way to learn what a package is for:

```text
$ go doc ./pkg/goformatters
package goformatters // import "github.com/golangci/golangci-lint/v2/pkg/goformatters"

func IsFormatter(name string) bool
func NewAnalyzer(logger logutils.Log, doc string, formatter Formatter) *analysis.Analyzer
type Formatter interface{ ... }
type MetaFormatter struct{ ... }
    func NewMetaFormatter(log logutils.Log, cfg *config.Formatters, runCfg *config.Run) (*MetaFormatter, error)
```

**Let gopls answer "who implements this?"** Implicit satisfaction is the feature that makes Go's small interfaces cheap, and the reason you cannot grep for implementations: an implementer never writes the interface's name. The language server can, and its command line works without an editor:

```text
$ gopls implementation pkg/goformatters/formatters.go:3:6
pkg/goformatters/gci/gci.go:19:6-15
pkg/goformatters/gofmt/gofmt.go:11:6-15
pkg/goformatters/gofumpt/gofumpt.go:14:6-15
pkg/goformatters/goimports/goimports.go:13:6-15
pkg/goformatters/golines/golines.go:11:6-15
pkg/goformatters/swaggo/swaggo.go:7:6-15
$ gopls call_hierarchy pkg/goformatters/formatters.go:5:2
caller[0]: ranges 34:30-36 in pkg/goformatters/analyzer.go from/to function NewAnalyzer in /…/gl/pkg/goformatters/analyzer.go:18:6-17
caller[1]: ranges 81:31-37 in pkg/goformatters/meta_formatter.go from/to function Format in /…/gl/pkg/goformatters/meta_formatter.go:67:25-31
identifier: function Format in pkg/goformatters/formatters.go:5:2-8
```

(gopls v0.25.0; the first query took 4 seconds on a cold cache.) `Formatter` is declared by its producer and has six implementations, which looks like the shape row 12 warns about, until you read Google's best practices on "Interface ownership and visibility": when "the interface is the product", a protocol many implementations follow, the producer declares it. Reading a codebase well includes recognising the exceptions the canon itself allows.

**Read the tests and examples next.** A package's `_test.go` files show its intended use with real inputs, and `Example` functions are documentation that compiles. golangci-lint has 190 test files; reading the one beside a package is faster than reading the package.

**Follow one request down.** Pick one operation (an HTTP route, a CLI command) and trace it from the handler or command to the storage call and back, with "go to definition" and `call_hierarchy`. You learn the layering, where errors are translated and where contexts begin, from one path; the rest of the codebase repeats it.

### The standard library as the reference style

When you want to know what idiomatic Go looks like for a problem, look for where the standard library solved it. `net/http`'s `Server.Shutdown`, from the pinned toolchain's `src/net/http/server.go`:

```go
// Shutdown gracefully shuts down the server without interrupting any
// active connections. Shutdown works by first closing all open
// listeners, then closing all idle connections, and then waiting
// indefinitely for connections to return to idle and then shut down.
// If the provided context expires before the shutdown is complete,
// Shutdown returns the context's error, otherwise it returns any
// error returned from closing the [Server]'s underlying Listener(s).
//
// When Shutdown is called, [Serve], [ServeTLS], [ListenAndServe], and
// [ListenAndServeTLS] immediately return [ErrServerClosed]. Make sure the
// program doesn't exit and waits instead for Shutdown to return.
//
// Shutdown does not attempt to close nor wait for hijacked
// connections such as WebSockets. The caller of Shutdown should
// separately notify such long-lived connections of shutdown and wait
// for them to close, if desired. See [Server.RegisterOnShutdown] for a way to
// register shutdown notification functions.
//
// Once Shutdown has been called on a server, it may not be reused;
// future calls to methods such as Serve will return ErrServerClosed.
func (s *Server) Shutdown(ctx context.Context) error {
	s.inShutdown.Store(true)

	s.mu.Lock()
	if s.h3 != nil {
		s.h3.shutdownCtx = ctx
	}
	lnerr := s.closeListenersLocked()
	for _, f := range s.onShutdown {
		go f()
	}
	s.mu.Unlock()
	s.listenerGroup.Wait()

	pollIntervalBase := time.Millisecond
	nextPollInterval := func() time.Duration {
		// Add 10% jitter.
		interval := pollIntervalBase + time.Duration(rand.IntN(int(pollIntervalBase/10)))
		// Double and clamp for next time.
		pollIntervalBase *= 2
		if pollIntervalBase > shutdownPollIntervalMax {
			pollIntervalBase = shutdownPollIntervalMax
		}
		return interval
	}

	timer := time.NewTimer(nextPollInterval())
	defer timer.Stop()
	for {
		if s.closeIdleConns() {
			return lnerr
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-timer.C:
			timer.Reset(nextPollInterval())
		}
	}
}
```

Read it against the checklist. The doc comment starts with the name and is a contract: the order of operations, what the error means, what it does *not* do (hijacked connections), the one thing the caller must do (wait for it to return), and that the value cannot be reused. The context is the first parameter and its cancellation is honoured at the only point where the function blocks for long. The lock is held for the shortest span and released before waiting on the listeners. The timer is stopped by `defer` on the line after it is made. And it polls, which row 33 tells you to question, with a comment above `shutdownPollIntervalMax` giving the reason: a non-polling design without a high runtime cost or contended mutexes "is left as an exercise for the reader". A senior reviewer accepts a smell that comes with its reason; that comment is the reason.

### Codebases worth reading

- **The standard library**, because it is the reference style and it is on your disk: `context` (807 lines, the whole cancellation model), `net/http` (18,724 lines in the top-level package, for API design under real compatibility constraints), `io` for the small-interface style.
- **`golang.org/x/sync/errgroup`**, 151 lines: a complete, widely used concurrency primitive you can read in one sitting, with every lifetime question answered.
- **A large modular tool** such as golangci-lint (180 packages) or the `go` command itself (`cmd/go` in the Go repository), for how a big program is cut into packages with `internal/`, and how plugins are registered.
- **A large service you depend on**, such as Prometheus or etcd: read the request path for one feature you use, which is the most useful hour of reading because it turns a black box into code.

## When your team's style differs from the canon

Every codebase has local conventions the canon does not mention, and some that contradict it. Google's guide addresses this directly in "Local consistency": where the guide says nothing, authors may choose, unless nearby code (the file or package, sometimes the team or project) has taken a consistent stance, in which case follow it. Its valid examples of local choices are `%s` against `%v` for printing errors and buffered channels against mutexes; its invalid ones are line-length limits and assertion-based testing libraries, which the guide itself rules on. When local style contradicts the guide and the impact is limited to one file, the guide says to surface it in review and file a bug rather than fix it in an unrelated change; but if a change would worsen the deviation, spread it to more API surfaces or more files, or introduce a bug, local consistency stops being a justification, and the author should clean up first or find a way that does not make the problem worse.

That gives a review rule. Consistency within a codebase beats your preference; it does not beat correctness, and it does not license spreading a known problem. A team that uses testify throughout gets new tests in testify, because two assertion styles in one package is worse than either; a team whose services store contexts in structs does not get a new one, because that is a bug with a style excuse.

Introducing a convention without a holy war comes down to four habits:

- **Make a tool say it.** A rule in `.golangci.yml` or `staticcheck.conf` is enforced the same for everyone and argued once. A rule that lives in reviewers' heads is argued in every pull request.
- **Write the reason down once**, in a short conventions document that links the canon section, so a review comment can be a link.
- **Change existing code in its own mechanical pull request**: `gofmt -r`, `go fix`, `gopls rename`, one kind of change per diff, nothing else in it. Mixed into a feature, a rename of 300 call sites hides the three lines that matter.
- **Grandfather, do not crusade.** New code follows the rule; old code changes when it is touched for other reasons or by the mechanical pass. A rule that requires rewriting the codebase before anyone can merge will be abandoned.

## What the community settled on, and where it still argues

Settled: `gofmt`, `go vet` on every test run, error handling and naming as Go Code Review Comments states them, consumer-side interfaces, and synchronous APIs. Every source cited here agrees, and the tools enforce much of it.

Still argued:

- **Assertion libraries.** Google's decisions forbid them in Google's code and the Go FAQ explains why `testing` has none; testify is nonetheless widely used, and many good teams use it. This course writes plain tests, as the table-driven lesson argues, and follows the local choice in a codebase that has made one.
- **How many linters.** Some teams run staticcheck alone; others enable dozens of golangci-lint linters. More linters find more, and each noisy one trains people to suppress warnings. Start from vet and staticcheck with the opt-in style checks, add a linter when a bug it would have caught reaches review, and remove one whose findings are mostly suppressed.
- **Producer-side interfaces.** CRC says "DO NOT DO IT" in capitals; Google's best practices name the cases where the producer should export one. Both are right about different situations, and the reviewer's job is to say which this is.
- **Nits at all.** One school leaves no nits, on the grounds that tools should carry them; the other labels them and lets the author decide. This course's position: if a tool can say it, configure the tool; if not, one labelled comment that groups them, never one comment per nit.

## When to break the rule

- **Generated code** (sqlc, protobuf, mocks) is exempt: Google's decisions exempt the generated protocol buffer API from several naming rules and say "human-written code is held to a higher standard". Review the generator's input instead.
- **An emergency fix** gets the correctness pass only. Style comments go into a follow-up issue, not into the incident.
- **A hot path with a profile** may break rows 26 and 34 on purpose, with a comment saying why, as `Shutdown`'s polling does.
- **A prototype that will be thrown away** needs a reviewer to confirm that it will be, and nothing more.

## How it fails in production

**The nit storm that misses the bug.** Symptom: a merged change with thirty resolved review comments causes an incident in its first week. Diagnosis: every comment was about naming or formatting; nobody reviewed lifetimes, error semantics or concurrency, and the tools that would have said the nits were not configured. Fix: configure the tools, review in passes from correctness down, and ask "what happens when two of these run at once?" on every change that writes state.

**Green tests, wrong behaviour.** Symptom: a bug that "the tests covered" reaches production. Diagnosis: the fake never fails the way the real dependency does (the opening's fake never refused a code), or the test exercises one goroutine. Fix: review tests for the failure paths they do not test, and require fakes that return the real thing's errors; run `-race` in CI.

**The style pull request that changed behaviour.** Symptom: a "rename only" change breaks a caller. Diagnosis: a rename of 400 lines hid a changed condition, and nobody read 400 identical lines carefully. Fix: mechanical changes made by a tool, alone in their diff, with the command in the description so a reviewer can rerun it and compare.

**Rubber-stamped large changes.** Symptom: changes over a thousand lines are approved within minutes and cause a disproportionate share of rollbacks. Diagnosis: no one can review that much carefully, so no one does. Fix: ask for a stack of smaller changes (refactor, then feature, then cleanup), as the mentorship lesson describes.

## What a reviewer flags

In other people's reviews of Go code, a senior engineer flags:

- **An unlabelled comment**: the author cannot tell what blocks. Fix: a label on every comment.
- **A comment a tool already printed.** Fix: enable the check and delete the comment.
- **A blocking comment without a reason or a fix.** Fix: the mechanism ("two requests both pass the check") and the change.
- **A review that never mentions goroutines, contexts or error semantics on a change that has them.** Fix: rows 1 to 10 first, every time.
- **A preference stated as a rule.** Fix: cite the canon section, or label it `suggestion:` and let it go.
- **Approval of a change whose tests cannot fail on the bug under discussion.** Fix: ask for the test that would.

## Exercises

The worked review above is the first exercise: review the "before" code yourself, then compare your list with the eleven comments. The second puts the checklist into code.

```exercise
id: cart-review-findings
title: "Make it idiomatic: address the review on the cart"
prompt: |
  `Cart` works and every test passes. A reviewer left ten comments on it.
  Address all of them without changing what the code does (the tests must
  stay green):

  1. `invalidQuantity`: error variables are named `errX` (staticcheck
     ST1012).
  2. Its message: error strings are lowercase and do not end with
     punctuation (ST1005).
  3. `Add`'s receiver is `this`: receivers are a short name for the type
     (ST1006),
  4. and the same on every method (ST1016).
  5. `Add`'s doc comment must start with the method's name (ST1020).
  6. `unit_price`: Go names are MixedCaps, never underscores (ST1003).
  7. `Total` has a value receiver on a type that holds a mutex, so every
     call copies the lock (`go vet` copylocks).
  8. No `else` after a branch that returns: keep the happy path at the
     left margin.
  9. `Receipt` is long and ends in a naked `return`: return its result
     explicitly. No bare `return` statements in the file.
  10. `getPrice`: no `Get` prefix on a function that returns something.
      Name it for what it returns, or inline it.

  Done when the tests pass, `go vet` and staticcheck (with ST1003, ST1016
  and ST1020 added) are quiet, and none of the last three rules is
  broken.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"slices"
    	"strings"
    	"sync"
    )

    // ErrUnknownSKU is returned for a SKU that is not in the price list.
    var ErrUnknownSKU = errors.New("unknown sku")

    var invalidQuantity = errors.New("Quantity must be positive.")

    // A Cart holds the lines of one order. It is safe for concurrent use.
    type Cart struct {
    	mu     sync.Mutex
    	prices map[string]int // cents, per unit
    	lines  map[string]int // quantity, per SKU
    }

    // NewCart returns an empty cart that prices SKUs from prices (in cents).
    func NewCart(prices map[string]int) *Cart {
    	return &Cart{prices: prices, lines: make(map[string]int)}
    }

    // adds qty units of sku to the cart.
    func (this *Cart) Add(sku string, qty int) error {
    	if qty <= 0 {
    		return invalidQuantity
    	}
    	this.mu.Lock()
    	defer this.mu.Unlock()
    	if _, ok := this.prices[sku]; ok {
    		this.lines[sku] += qty
    		return nil
    	} else {
    		return fmt.Errorf("add %q: %w", sku, ErrUnknownSKU)
    	}
    }

    // Total returns the price of everything in the cart, in cents.
    func (c Cart) Total() int {
    	c.mu.Lock()
    	defer c.mu.Unlock()
    	total := 0
    	for sku, qty := range c.lines {
    		total += c.getPrice(sku) * qty
    	}
    	return total
    }

    // Receipt returns one line per SKU, sorted, then the total.
    func (cart *Cart) Receipt() (receipt string) {
    	cart.mu.Lock()
    	skus := make([]string, 0, len(cart.lines))
    	for sku := range cart.lines {
    		skus = append(skus, sku)
    	}
    	cart.mu.Unlock()
    	slices.Sort(skus)
    	var b strings.Builder
    	for _, sku := range skus {
    		cart.mu.Lock()
    		qty, unit_price := cart.lines[sku], cart.getPrice(sku)
    		cart.mu.Unlock()
    		fmt.Fprintf(&b, "%s x%d %s\n", sku, qty, formatCents(qty*unit_price))
    	}
    	fmt.Fprintf(&b, "total %s\n", formatCents(cart.Total()))
    	receipt = b.String()
    	return
    }

    func (c *Cart) getPrice(sku string) int {
    	return c.prices[sku]
    }

    func formatCents(amountInCents int) string {
    	return fmt.Sprintf("%d.%02d", amountInCents/100, amountInCents%100)
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"testing"
    )

    func newTestCart() *Cart {
    	return NewCart(map[string]int{"TEA-01": 450, "MUG-02": 1200, "PAD-03": 99})
    }

    func TestAddAndTotal(t *testing.T) {
    	c := newTestCart()
    	if err := c.Add("TEA-01", 2); err != nil {
    		t.Fatalf("Add(%q, 2) = %v, want nil", "TEA-01", err)
    	}
    	if err := c.Add("MUG-02", 1); err != nil {
    		t.Fatalf("Add(%q, 1) = %v, want nil", "MUG-02", err)
    	}
    	if err := c.Add("TEA-01", 1); err != nil {
    		t.Fatalf("Add(%q, 1) = %v, want nil", "TEA-01", err)
    	}
    	if got, want := c.Total(), 3*450+1200; got != want {
    		t.Errorf("Total() = %d, want %d", got, want)
    	}
    }

    func TestAddRejectsAnUnknownSKU(t *testing.T) {
    	c := newTestCart()
    	err := c.Add("HAT-99", 1)
    	if !errors.Is(err, ErrUnknownSKU) {
    		t.Errorf("Add(%q, 1) = %v, want an error wrapping ErrUnknownSKU", "HAT-99", err)
    	}
    	if got := c.Total(); got != 0 {
    		t.Errorf("Total() after a rejected Add = %d, want 0", got)
    	}
    }

    func TestAddRejectsANonPositiveQuantity(t *testing.T) {
    	c := newTestCart()
    	for _, qty := range []int{0, -3} {
    		if err := c.Add("TEA-01", qty); err == nil {
    			t.Errorf("Add(%q, %d) = nil, want an error", "TEA-01", qty)
    		}
    	}
    	if got := c.Total(); got != 0 {
    		t.Errorf("Total() after rejected Adds = %d, want 0", got)
    	}
    }

    func TestEmptyCartTotalsZero(t *testing.T) {
    	if got := newTestCart().Total(); got != 0 {
    		t.Errorf("Total() of an empty cart = %d, want 0", got)
    	}
    }

    func TestReceiptListsSortedLinesAndTheTotal(t *testing.T) {
    	c := newTestCart()
    	for _, line := range []struct {
    		sku string
    		qty int
    	}{{"PAD-03", 3}, {"MUG-02", 1}, {"TEA-01", 2}} {
    		if err := c.Add(line.sku, line.qty); err != nil {
    			t.Fatalf("Add(%q, %d) = %v, want nil", line.sku, line.qty, err)
    		}
    	}
    	want := "MUG-02 x1 12.00\nPAD-03 x3 2.97\nTEA-01 x2 9.00\ntotal 23.97\n"
    	if got := c.Receipt(); got != want {
    		t.Errorf("Receipt() = %q, want %q", got, want)
    	}
    }

    func TestReceiptOfAnEmptyCart(t *testing.T) {
    	if got, want := newTestCart().Receipt(), "total 0.00\n"; got != want {
    		t.Errorf("Receipt() of an empty cart = %q, want %q", got, want)
    	}
    }
lints: [ST1003, ST1016, ST1020]
forbid:
  - pattern: 'return[^\n]*\n\s*\}\s*else\b'
    message: "An else after a branch that returns pushes the happy path to the right. Return early and let the rest run at the left margin (Go Code Review Comments, \"Indent Error Flow\")."
  - pattern: '(?m)^\s*return\s*$'
    message: "A bare return in a long function hides what is returned. Return the value explicitly (Go Code Review Comments, \"Named Result Parameters\")."
  - pattern: 'func\s*(\([^)]*\)\s*)?[gG]et[A-Z]'
    message: "Go names a function that returns something for the thing it returns, without a Get prefix (Google's style decisions, \"Getters\")."
hints:
  - "Start with the tools: each staticcheck and vet finding names its line and its fix. That is seven of the ten."
  - "When `Total` gets a pointer receiver, `Receipt` can no longer call it while holding the lock without deadlocking. An unexported helper that assumes the lock is held lets both use the same sum."
  - "`Receipt` is simpler if it holds the lock once, for the whole function. `slices.Sorted(maps.Keys(m))` gives the sorted SKUs in one expression."
```

## Where this leads: the capstone

This lesson closes the track. What remains is the capstone, a production service you build on your own machine: an HTTP API on `net/http`, Postgres through pgx and sqlc, `slog`, graceful shutdown, a container image and CI. There the race detector, a real database and a profiler exist, so rows 1, 5 and 32 to 34 of the checklist can be tested rather than argued. When it is done, review your own capstone with the checklist, in order, before you compare it with the reference, and label every finding as you would for a colleague.

## Senior signals

- You review in passes, correctness and lifetimes first, and you can say for any Go change who owns each goroutine, what each error means to its caller, and what happens when two requests interleave.
- You cite the canon by section ("Indent Error Flow", Google's "Getters") and know which source says what, including where Google's guide and Go Code Review Comments differ.
- You know which rules tools enforce (vet's `copylocks`, staticcheck's ST1005, ST1006, ST1012 by default and ST1003, ST1016, ST1020 to ST1022 opt-in, errcheck, errorlint) and you move rules into tools instead of comments.
- Your review comments are labelled, ordered by weight, and each blocking one carries the mechanism and the fix; nits are grouped and attributed to the tool that will say them next time.
- You review tests for what they cannot catch: fakes that never fail, single-goroutine tests of concurrent code, sleeps.
- You find your way around a large Go codebase with `go list`, `go doc` and gopls (`implementation`, `call_hierarchy`), starting from `go.mod`, `cmd/` and the wiring in `main`.
- You apply local consistency as Google's guide states it: follow the codebase where the canon is silent, never use it to spread a bug, and introduce conventions through tools and mechanical changes.

## Check yourself

```quiz
- q: |-
    A teammate asks for review of this method. Which comment matters most?

    ```go
    func (s *Store) Reserve(ctx context.Context, sku string, qty int) error {
    	stock, err := s.Stock(ctx, sku)
    	if err != nil {
    		return fmt.Errorf("Reserve failed: %v", err)
    	}
    	if stock < qty {
    		return ErrOutOfStock
    	}
    	_, err = s.db.ExecContext(ctx, `UPDATE stock SET n = $1 WHERE sku = $2`, stock-qty, sku)
    	return err
    }
    ```
  options: ["`Reserve` should take an options struct, not three parameters", "The error string is capitalised and says \"failed\"", "`%v` should be `%w` so callers can inspect the cause", "Two concurrent calls can both pass the check and oversell"]
  answer: 3
  explanation: >-
    The read, the check and the write are separate statements, so two reservations of the last units both read the same stock, both pass, and both write stock-qty: units sold twice, one decrement recorded. The fix is one conditional statement, UPDATE ... SET n = n - $1 WHERE sku = $2 AND n >= $1, checking rows affected. The error-string and %w points are real but minor, and staticcheck reports the first; three parameters do not need an options struct.
- q: |-
    Four review comments were left on this handler. Which one is a nit?

    ```go
    func (h *Handler) Delete(w http.ResponseWriter, r *http.Request) {
    	userId := r.PathValue("id")
    	if err := h.Users.Delete(r.Context(), userId); err != nil {
    		http.Error(w, err.Error(), http.StatusInternalServerError)
    		return
    	}
    	go h.Audit.Record(userId, "deleted")
    	w.WriteHeader(http.StatusNoContent)
    }
    ```
  options: ["Nothing owns the audit goroutine; a failed record is never seen", "`userId` should be `userID`; staticcheck's ST1003 reports it", "A missing user returns 500; is there a not-found error to map to 404?", "`err.Error()` sends internal errors to the client; log it, send a fixed text"]
  answer: 1
  explanation: >-
    The initialism is a real convention (Go Code Review Comments, "Initialisms") but it changes nothing at run time, and ST1003 will report it once enabled, so it is a labelled nit or a lint setting. Leaking error text, an unowned goroutine whose error is dropped (an audit record that silently fails), and a wrong status for a missing user are behaviour, and each blocks.
- q: |-
    What does this print?

    ```go
    package main

    import (
    	"database/sql"
    	"errors"
    	"fmt"
    )

    func main() {
    	err := fmt.Errorf("get code %q: %v", "SPRING", sql.ErrNoRows)
    	fmt.Println(err == sql.ErrNoRows, errors.Is(err, sql.ErrNoRows))
    	err = fmt.Errorf("get code %q: %w", "SPRING", sql.ErrNoRows)
    	fmt.Println(err == sql.ErrNoRows, errors.Is(err, sql.ErrNoRows))
    }
    ```
  options: ["`false false`, then `true true`", "`false true`, then `false true`", "`true true`, then `true true`", "`false false`, then `false true`"]
  answer: 3
  explanation: >-
    fmt.Errorf always returns a new error value, so == with sql.ErrNoRows is false either way. With %v the cause is formatted into text and the chain is lost, so errors.Is is false too; with %w the new error wraps the cause and errors.Is finds it. This is the worked review's 404-that-became-500: the store wrapped with %v and the handler compared with ==.
- q: >-
    Google's style guide, in "Local consistency", gives examples of style choices a codebase may make locally and expect new code to follow. Which of these is one of its valid examples?
  options: ["A line-length limit of 100 columns", "Printing errors with `%s` rather than `%v`", "Naming receivers `self` across a package", "Writing tests with an assertion library"]
  answer: 1
  explanation: >-
    The guide's valid local choices are %s against %v for errors and buffered channels against mutexes, matters it has no rule on. It lists line-length limits and assertion-based testing libraries as invalid local considerations, because the guide itself rules on both, and self as a receiver name contradicts its receiver-name decision. Local consistency fills the guide's silences; it does not override its decisions.
- q: >-
    In a 180-package module you need every type that implements the interface `Formatter`, declared at formatters.go line 3. Which command finds them all?
  options: ["`go doc ./pkg/goformatters Formatter`", "`go list -deps ./... | grep formatter`", "`gopls implementation formatters.go:3:6`", "`grep -rn 'Formatter' .`"]
  answer: 2
  explanation: >-
    Go interfaces are satisfied implicitly, so an implementation never mentions the interface's name: grep finds the declaration and its users, not the six types with matching methods. go doc prints the interface's methods, and go list lists packages. gopls type-checks the module and answers the question directly; measured on golangci-lint it listed all six implementations in about four seconds.
```
