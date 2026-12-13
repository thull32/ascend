---
slug: errors-are-values
title: "Errors are values: wrap with %w, inspect with errors.Is, handle each failure once"
description: Why a Go error is a return value the caller must decide about, what %w records and when not to use it, errors.Is, errors.As and errors.AsType against the == bug, sentinel, typed and opaque errors, logging once, message conventions, errors.Join, and where the community still argues, with the costs measured and the Rust equivalents named.
minutes: 55
difficulty: medium
tags: [go, golang, errors, error-wrapping, errors-is, errors-as, logging, api-design, languages]
---
A Python service loads a user's settings and turns failures into HTTP statuses. It has run for years:

```python
import json
import logging

log = logging.getLogger(__name__)


class NotFound(Exception):
    pass


def load_settings(store, user_id):
    try:
        return json.loads(store.get(user_id))  # store.get raises NotFound
    except Exception:
        log.exception("Failed to load settings for %s", user_id)
        raise


def settings_status(store, user_id):
    try:
        load_settings(store, user_id)
        return 200
    except NotFound:
        return 404
    except Exception:
        log.exception("Request failed")
        return 500
```

It works because of three things Python does for you. A bare `raise` re-raises the same exception object, so `except NotFound` in the caller still matches. The exception unwinds through every frame between `raise` and `except` without any code in those frames. And `log.exception` prints a traceback, so the log says where the failure started even when the message does not.

Here is the port, as written in the first month of Go. It compiles, `go vet` is quiet, and the happy path works:

```go
func LoadSettings(s *Store, userID string) (Settings, error) {
	raw, err := s.Get(userID)
	if err != nil {
		log.Printf("Failed to load settings for %s: %v", userID, err)
		return Settings{}, fmt.Errorf("Failed to load settings: %v", err)
	} else {
		var st Settings
		if err := json.Unmarshal(raw, &st); err != nil {
			log.Printf("Failed to decode settings: %v", err)
			return Settings{}, err
		}
		return st, nil
	}
}

func SettingsStatus(s *Store, userID string) int {
	_, err := LoadSettings(s, userID)
	if err == ErrNotFound {
		return http.StatusNotFound
	}
	if err != nil {
		log.Printf("Request failed: %v", err)
		return http.StatusInternalServerError
	}
	return http.StatusOK
}
```

Asked for a user who exists, a user who does not, and a user whose stored JSON is truncated, it prints (log lines and statuses interleaved, timestamps off):

```text
u-1 -> 200
Failed to load settings for u-404: not found
Request failed: Failed to load settings: not found
u-404 -> 500
Failed to decode settings: unexpected end of JSON input
Request failed: unexpected end of JSON input
u-7 -> 500
```

The missing user gets a 500. `SettingsStatus` compared with `==` and worked until someone added the `fmt.Errorf` for context; now the error it receives is a new value that merely contains the text "not found". Every failure is logged twice. The last line, the one the on-call engineer reads, does not say which user's settings were corrupt, because the decode error was returned bare. And `staticcheck` adds a fourth comment by itself:

```text
habit.go:36:22: error strings should not be capitalized (ST1005)
```

Each bug leans on a Python mechanism (identity-preserving re-raise, tracebacks, silent unwinding) that Go does not have. This lesson is about what Go has instead, starting where [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) stops with `%w`, `errors.Is` and `errors.As`.

## An error is a value the caller must decide about

`error` is a predeclared interface with one method, `Error() string`. Any type with that method is an error, and a failure is the last return value of a function, `nil` on success. Nothing unwinds. When `s.Get` fails, control returns to `LoadSettings` exactly as it does on success, and the next line of `LoadSettings` decides what happens. At every call that can fail, the caller makes one of three moves:

1. **Handle it**: the failure stops here. Retry, fall back to a default, map it to a status code, log it and carry on with the next item. The error is not returned.
2. **Wrap it and return it**: add what this function knows and the callee did not (which user, which file, which step), keep the original inside, and return.
3. **Translate it**: return a different error of your own, because the original is an implementation detail your caller should not depend on.

Python makes a fourth move the default: do nothing, and the exception passes through. In Go, doing nothing means writing `return err`, which a reviewer can see. That is the trade: every place a function can fail is visible with what it does about it, at the cost of three lines per call and no traceback, which is why context has to be written by hand.

Is it also faster? Measured on this lesson's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2) with `testing.Benchmark`, nine runs, lowest and highest shown; Python 3.14.7 with `timeit`, best of five, three runs:

| Failure path | Cost per failure | Allocations |
|---|---|---|
| Go: return a sentinel error | 0.9–1.0 ns | 0 |
| Go: return it 20 frames up, checked at each frame | 19–20 ns | 0 |
| Go: wrap with `fmt.Errorf("parse field %d: %w", …)` | 74–98 ns | 3 |
| Go: `panic`, `recover` in a deferred function 1 frame up | 122–132 ns | 0 |
| Go: `panic`, `recover` 20 frames up | 326–377 ns | 0 |
| Python: `raise`, `except` 1 frame up (a plain return: 20–21 ns) | 121–126 ns | |
| Python: `raise`, `except` 20 frames up | 1,054–1,063 ns | |

Returning an error costs what returning a value costs, so Go can afford to make every failure explicit; a panic unwound 20 frames costs over fifteen times as much. The expensive step in ordinary Go is building the message (three allocations for a `%w` wrap), which happens only on failure and buys the context a traceback would have given. The next lesson covers what `panic` is for.

The stance behind the mechanism is Rob Pike's post on the Go blog, ["Errors are values"](https://go.dev/blog/errors-are-values) (2015): values can be programmed, so error handling can be designed rather than repeated. `bufio.Scanner` does not return an error from `Scan`; it records the first one, returns `false`, and reports it from `Err()` after the loop. Pike's `errWriter` does the same for writes: it becomes a no-op after its first failure and keeps the error, so eight writes need one check. When the same `if err != nil` appears five times in a row, ask whether a value could carry the error instead. The post ends its argument with the other half: whatever you do, always check your errors.

## `%w` builds a chain

Here is the settings code as a Go engineer writes it. The store names the user in its own errors; `LoadSettings` adds what only it knows; `SettingsStatus` is the one place that decides:

```go
// Get returns the raw settings of a user. Its errors name the user.
func (s *Store) Get(userID string) ([]byte, error) {
	raw, ok := s.rows[userID]
	if !ok {
		return nil, fmt.Errorf("user %s: %w", userID, ErrNotFound)
	}
	return raw, nil
}

func LoadSettings(s *Store, userID string) (Settings, error) {
	raw, err := s.Get(userID)
	if err != nil {
		return Settings{}, fmt.Errorf("load settings: %w", err)
	}
	var st Settings
	if err := json.Unmarshal(raw, &st); err != nil {
		return Settings{}, fmt.Errorf("decode settings of %s: %w", userID, err)
	}
	return st, nil
}

// SettingsStatus is the boundary: it decides, and it is the only place that logs.
func SettingsStatus(s *Store, userID string) int {
	_, err := LoadSettings(s, userID)
	switch {
	case err == nil:
		return http.StatusOK
	case errors.Is(err, ErrNotFound):
		return http.StatusNotFound
	default:
		log.Printf("settings request: %v", err)
		return http.StatusInternalServerError
	}
}
```

```text
u-1 -> 200
u-404 -> 404
settings request: decode settings of u-7: unexpected end of JSON input
u-7 -> 500
```

One log line per failure, a 404, and a line that names the user. What changed is `%w`. The `fmt.Errorf` documentation is precise about it: with a `%w` verb, "the returned error will implement an Unwrap method returning the operand"; otherwise `%w` is a synonym for `%v`. The text is identical; `%w` also keeps the original error value reachable, where `%v` keeps only its string. The sequence of errors you get by calling `Unwrap` repeatedly is the *chain* (the Go 1.13 blog post's word). Walking it for the missing user with `errors.Unwrap`:

| Step | Dynamic type | `Error()` | `Unwrap()` returns |
|---|---|---|---|
| 1 | `*fmt.wrapError` | `load settings: user u-404: not found` | the error from `Get` |
| 2 | `*fmt.wrapError` | `user u-404: not found` | `ErrNotFound` |
| 3 | `*errors.errorString` | `not found` | nothing: it has no `Unwrap` method |

Each layer's message already contains the layers below it, so printing the outermost error prints the whole story, outermost first. You rarely call `errors.Unwrap` yourself; the Go 1.13 post ("Working with Errors in Go 1.13", Damien Neil and Jonathan Amsterdam) recommends `errors.Is` and `errors.As`, which walk the whole chain in one call. Since Go 1.20 a chain can branch: an `Unwrap() []error` method, produced by `fmt.Errorf` with several `%w` verbs or by `errors.Join`, makes it a tree, which `Is` and `As` search depth-first.

Go 1.27's `go vet` added one check here: its printf analyzer reports `fmt.Errorf("…: %w", p)` when `p` is a `*E` and `E` itself implements `error`, because wrapping a pointer to an error makes later `errors.Is` and type checks fail in confusing ways.

### When not to wrap

`%w` is a promise. The 1.13 post's section "Whether to Wrap" says it in one sentence: wrapping an error makes that error part of your API. Its example is a `LookupUser` built on `database/sql`: wrap with `%w` and a caller can write `errors.Is(err, sql.ErrNoRows)`, and from then on `LookupUser` must keep returning `sql.ErrNoRows` even on another database package. The rule: wrap to expose an error to callers, not when that would expose implementation details. Wrap the error from an `io.Reader` the caller passed you; do not wrap the error from the database you happen to use behind the interface. Translate it instead, into a sentinel or type of your own:

```go
if errors.Is(err, sql.ErrNoRows) {
	return User{}, fmt.Errorf("user %s: %w", email, ErrNotFound) // our sentinel, our promise
}
return User{}, fmt.Errorf("lookup user %s: %v", email, err) // text for humans, no promise
```

Google's best-practices guide, "Adding information to errors", draws the same line: `%w` inside your application, and `%v` or a translation to a canonical error space (gRPC status codes, say) at system boundaries such as RPC, IPC and storage.

## `errors.Is` and `errors.As` look through the chain

`==` compares the outermost error only, and so does a type assertion such as `err.(*fs.PathError)`. Both work the day they are written and break the day any layer adds context, which is the opening's 500. Here is what each sees for a missing file wrapped once:

```go
func loadConfig(path string) error {
	f, err := os.Open(path)
	if err != nil {
		return fmt.Errorf("load config: %w", err)
	}
	return f.Close()
}

func main() {
	err := loadConfig("/etc/ascend/missing.toml")
	fmt.Println(err)

	_, isPathErr := err.(*fs.PathError)
	fmt.Println("err == fs.ErrNotExist:      ", err == fs.ErrNotExist)
	fmt.Println("err.(*fs.PathError) ok:     ", isPathErr)
	fmt.Println("errors.Is(err, ErrNotExist):", errors.Is(err, fs.ErrNotExist))

	var pe *fs.PathError
	if errors.As(err, &pe) {
		fmt.Println("errors.As:     op", pe.Op, "path", pe.Path)
	}
	if pe, ok := errors.AsType[*fs.PathError](err); ok {
		fmt.Println("errors.AsType: op", pe.Op, "path", pe.Path)
	}

	for e := err; e != nil; e = errors.Unwrap(e) {
		fmt.Printf("%-18T == ErrNotExist: %-5v  %q\n", e, e == fs.ErrNotExist, e.Error())
	}
}
```

```text
load config: open /etc/ascend/missing.toml: no such file or directory
err == fs.ErrNotExist:       false
err.(*fs.PathError) ok:      false
errors.Is(err, ErrNotExist): true
errors.As:     op open path /etc/ascend/missing.toml
errors.AsType: op open path /etc/ascend/missing.toml
*fmt.wrapError     == ErrNotExist: false  "load config: open /etc/ascend/missing.toml: no such file or directory"
*fs.PathError      == ErrNotExist: false  "open /etc/ascend/missing.toml: no such file or directory"
syscall.Errno      == ErrNotExist: false  "no such file or directory"
```

Look at the last three lines: no error in the chain is equal to `fs.ErrNotExist`, and `errors.Is` still says yes. The `errors.Is` documentation gives the rule: an error matches a target if it is equal to it *or* if it has a method `Is(error) bool` that returns true for it. `syscall.Errno` has such a method, and `ENOENT` answers true for `fs.ErrNotExist`, so `errors.Is` walks the chain, reaches the `Errno` at step 3 and asks it. That is how one sentinel stands for "not found" across every operating system without the `os` package exposing errno values in its API.

`errors.As` is the type-assertion equivalent: it finds the first error in the chain assignable to the target's type and stores it there, which is why it takes a pointer to a variable. `errors.AsType`, new in Go 1.26, is the generic form: it returns the match and a bool, needs no variable declared in advance, and cannot be called with the wrong kind of pointer (`errors.As` panics at run time if its target is not a non-nil pointer to an error or interface type). The `errors.As` documentation now says "For most uses, prefer AsType", and `go fix` on Go 1.27 rewrites the two-line `As` form into the one-line `AsType` form for you. Older code and code that must build on Go 1.25 keeps `errors.As`.

So the rule is mechanical: compare errors with `errors.Is`, never `==` or a `switch err`; extract typed errors with `errors.AsType` or `errors.As`, never a type assertion or a type switch. The one standing exception is below, under "When to break the rule". Neither `go vet` nor staticcheck flags `==` on errors, even with every staticcheck check enabled; golangci-lint's `errorlint` linter does.

## Three shapes of error

A package that returns errors chooses, for each failure a caller might act on, how the caller recognises it. There are three shapes:

```go
// Sentinel: a value callers compare against with errors.Is. Part of the API forever.
var ErrUnavailable = errors.New("service unavailable")

// Typed: carries data the caller acts on. Callers extract it with errors.As.
type RateLimitError struct {
	RetryAfter time.Duration
}

func (e *RateLimitError) Error() string {
	return fmt.Sprintf("rate limited: retry after %v", e.RetryAfter)
}

// Is lets errors.Is(err, ErrUnavailable) match a rate limit too: callers that
// only care whether to back off need not know the type.
func (e *RateLimitError) Is(target error) bool { return target == ErrUnavailable }

// Opaque, checked by behaviour: the caller asks a question through an
// interface and never names the type that answers it.
func IsTimeout(err error) bool {
	var t interface{ Timeout() bool }
	return errors.As(err, &t) && t.Timeout()
}
```

`errors.As` accepts a pointer to an interface type, so `IsTimeout` finds any error in the chain with a `Timeout() bool` method: `context.DeadlineExceeded` has one, as do `*fs.PathError` and `*url.Error`. Wrapped as `fetch prices: context deadline exceeded`, `IsTimeout` returned true; for the rate-limit error, false.

| | Sentinel | Typed | Opaque, by behaviour |
|---|---|---|---|
| Standard-library examples | `io.EOF`, `sql.ErrNoRows`, `fs.ErrNotExist`, `context.Canceled` | `*fs.PathError` (`Op`, `Path`, `Err`), `*json.SyntaxError` (`Offset`), `*strconv.NumError` | `net.Error`'s `Timeout()`, `os.IsTimeout` |
| The caller learns | Which failure | Which failure, plus data: a path, an offset, a retry delay | One answer to one question |
| The caller writes | `errors.Is(err, pkg.ErrX)` | `errors.AsType[*pkg.XError](err)` | `errors.As` into an interface, or your predicate |
| Your package commits to | The value, forever; callers import your package to compare | The type and its exported fields, forever | A method's meaning |
| Right when | A condition with no data: end of input, not found, already exists | The caller needs data to act: retry after, which line, which field | The caller only needs a yes or no, and the error comes from code you do not control |

Dave Cheney's talk, published as ["Don't just check errors, handle them gracefully"](https://dave.cheney.net/2016/04/27/dont-just-check-errors-handle-them-gracefully) (2016), argued for the third column: sentinels and error types couple caller to package, so return opaque errors and let callers "assert errors for behaviour, not type". Behaviour interfaces age too, though. `net.Error` has a `Temporary()` method that is now deprecated, with the comment that temporary errors are not well defined and most of them are timeouts; a question you publish is as permanent as a value or a type.

Three optional methods let a type take part in the chain. It can implement `Unwrap() error` to join the chain (`*fs.PathError` does, which is how `errors.Is` reached the `Errno` above), `Is(error) bool` to match a sentinel it is not equal to, and `As(any) bool` to present itself as another type. The `Is` documentation adds one constraint: compare shallowly, and never call `Unwrap` inside `Is`, because `errors.Is` already walks the chain.

## Handle an error once

Cheney's talk ends with the rule the opening breaks: handle an error once. Handling means inspecting the error and making a decision, and logging is a decision. Code that logs an error and then returns it has made two: it told the log, and it told its caller, who will tell the log again. Google's best-practices guide says the same under "Logging errors": if you return an error, it is usually better not to log it yourself, and let the caller decide, which avoids logspam.

The opening's output shows the cost: two log lines per failure, three with a third layer. An alert on error lines per minute counts each failure several times, a search for one request finds several messages that look unrelated, and the line with the most context is rarely the last one. Worse, the layers that log tend not to wrap ("it is already in the log"), so the error that reaches the top has the least context of all; the first exercise has exactly this shape.

The place to handle is the *boundary*: the code that knows what a failure means for the work as a whole. An HTTP handler turns it into a status and logs once. A job loop logs and moves to the next item. `main` prints it and exits non-zero. Everything below the boundary wraps and returns, and adds context on the way up so that the boundary's one log line carries it all. Where the boundary is in a service, and how to map errors to responses without leaking internals, is the subject of [API and error design](/learn/senior-craft/software-craft/api-and-error-design); the Rust track's [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) builds the same thing with `IntoResponse`.

## Writing the message

Every rule here follows from one fact: an error message is read as part of a longer sentence that you do not write.

- **Lowercase, no trailing punctuation.** Go Code Review Comments, "Error Strings": error strings should not be capitalized (unless they begin with a proper noun or acronym) or end with punctuation, "since they are usually printed following other context". Its example is `log.Printf("Reading %s: %v", filename, err)`, which would otherwise print a capital letter mid-message. Google's style decisions page, "Error strings", says the same and notes that a full message shown to a person (a log line, a UI) follows different rules. staticcheck's ST1005 enforces it, and it is on by default.
- **Say what was being attempted, in a few words.** `load settings`, `decode settings of u-7`, `parse field 3`. The wrapped error says what went wrong; your prefix says what you were doing.
- **Add only what the callee did not have.** Google's best-practices guide, "Adding information to errors", has the example: `os.Open` already puts the path in its error, so `fmt.Errorf("could not open settings.txt: %v", err)` prints the path twice, while `load launch code settings: open settings.txt: no such file or directory` adds meaning. In the opening, `Get` names the user, so `LoadSettings` does not; the JSON decoder does not know the user, so the decode wrap does.
- **No "failed to".** The same section calls "failed to", "couldn't" and "unable to" stop words: they add nothing (an error already means something failed) and pile up as `failed to X: failed to Y: failed to Z: error`. Reviewers trim them, and `fmt.Errorf("failed: %v", err)` with nothing else should be `return err`.
- **`%w` at the end.** The same guide's "Placement of %w in errors" explains that the chain's structure does not depend on where `%w` sits, but the text does: with `…: %w` at the end of every layer, the message reads outermost to innermost, the order of the chain. Its one exception is a sentinel that names a category (`%w: invalid header`), which reads better first.

Applied to the opening, the chain reads as one sentence from the request down to the cause: `settings request: decode settings of u-7: unexpected end of JSON input`.

## The happy path at the left margin

Go Code Review Comments, "Indent Error Flow": keep the normal code path at a minimal indentation, and indent the error handling, dealing with it first. That means no `else` after an `if` that returns. The opening's `if err != nil { … return } else { … }` pushes the success path one level in, and every further check pushes it in again. With early returns, a Go function reads down the left margin as the success story, and each indented block is one way out. Google's decisions page ("Indent error flow") adds that a variable used for more than a few lines should be declared before the `if`, not in its initialiser.

The neighbouring rule, "In-Band Errors", is why Go functions return `(value, error)` or `(value, ok)` rather than `-1` or `""` for failure: the second result cannot be ignored by accident, because `Parse(Lookup(key))` stops compiling when `Lookup` returns two values. The same section allows values like `-1` and `""` when they are valid results the caller need not treat differently, and notes that the `strings` package returns in-band values at the cost of more diligence from the programmer.

## Several errors at once: `errors.Join`

Some operations should report every failure, not the first: validating a configuration, closing five resources. Go 1.20 added `errors.Join`, which wraps a list of errors (dropping `nil`s, and returning `nil` if all are `nil`) and prints them one per line:

```go
func (c Config) Validate() error {
	var errs []error
	if c.Addr == "" {
		errs = append(errs, fmt.Errorf("addr: %w", ErrMissing))
	}
	if c.Replicas < 1 {
		errs = append(errs, fmt.Errorf("replicas: %d is below 1", c.Replicas))
	}
	return errors.Join(errs...) // nil when errs is empty
}
```

```text
addr: missing
replicas: 0 is below 1
true true
true
```

The third line is `errors.Is(err, ErrMissing)` and `errors.Unwrap(err) == nil`: `Is` and `As` search every joined error, while `errors.Unwrap` follows only `Unwrap() error` and returns `nil` for a joined error, one more reason to use `Is` and `As` and not walk chains yourself. The newline separator makes a joined error awkward inside a one-line log message; log it as a structured attribute. Joining the error from a deferred `Close` with the function's own error is the main use in practice, and it belongs to the next lesson, on [panics, `defer` and cleanup](/learn/go/errors-and-types/panics-defer-and-cleanup).

## The nil that is not nil

One error bug has nothing to do with wrapping. An interface value is `nil` only when both its type and its value are, so a function that returns a nil `*MyError` through an `error` result returns a non-nil error, and the caller reports a failure whose message is `<nil>`. [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) shows the output and [methods and interfaces](/learn/go/the-go-way/methods-and-interfaces) the mechanism. The error-specific rules are short: declare error results and variables as `error`, never as a concrete pointer type, and return a literal `nil` on success. Google's decisions page, "Returning errors", gives the same reason for exported functions returning `error` rather than a concrete type.

## The same ideas in Rust

Rust reached the same three ideas by a different road; the Rust track's [errors as values](/learn/rust/errors-and-types/errors-as-values) and [library errors with thiserror](/learn/rust/errors-and-types/library-errors-with-thiserror) are the counterparts of this lesson.

| Idea | Rust | Go | Where they differ |
|---|---|---|---|
| Propagate | `?` returns `Err(From::from(e))` | `if err != nil { return …, fmt.Errorf("…: %w", err) }` | Rust's conversion is one `From` impl, global and invisible at the call site; Go writes the context at each call site, visible and repeated |
| Branch on the kind | `match` on enum variants | `errors.Is` for sentinels, `errors.AsType` for types | Rust's `match` is checked for exhaustiveness at compile time (`#[non_exhaustive]` opts out across crates); Go's set of errors is always open, so a `switch` needs a `default` and nothing tells you a case is missing |
| Keep the cause | `source()` | `Unwrap()` | Rust asks a wrapper to return its cause from `source()` *or* print it in `Display`, not both, and a reporter walks the chain; Go's `%w` does both, so `Error()` on the outermost value is the whole report and nobody walks the chain to print it |
| Hide a dependency's error | Box it, or an opaque struct | `%v`, or translate to your own sentinel | Same rule: what you expose is API |
| Messages | lowercase, no trailing punctuation (API Guidelines, C-GOOD-ERR) | lowercase, no trailing punctuation ("Error Strings") | Identical, for the identical reason: messages get concatenated |

So a Go error logged with `%v` is the whole chain, while a Rust error printed with `{}` is one layer and needs a reporter (or `anyhow`'s `{:#}`). And when a library adds a failure, Rust's compiler lists every `match` to update, while Go's `default` absorbs it silently.

## What the community settled on, and where it still argues

Everything above this section is written down in the canon and broadly followed. Three arguments are still live.

**The verbosity.** Complaints about `if err != nil` have topped the Go developer survey for years. The Go team made three full proposals (the 2018 `check`/`handle` draft, the 2019 `try` built-in, and a 2024 `?` operator borrowed from Rust), and none reached consensus. Robert Griesemer's post on the Go blog, "[ On | No ] syntactic support for error handling" (June 2025), records the decision: for the foreseeable future the Go team will stop pursuing syntactic changes for error handling and will close proposals that are primarily about syntax. The post's argument for the status quo is worth knowing: the verbosity matters less when errors are actually handled (with context, the boilerplate is a smaller share of the code), and a dedicated `if` is easier to debug than a hidden return.

**Sentinel, typed or opaque.** Cheney's 2016 talk says avoid sentinels and avoid exported error types. The Go 1.13 post and Google's best-practices guide ("Error structure") treat sentinels wrapped with `%w` and checked with `errors.Is` as the normal way to make a condition identifiable, since wrapping removed the worst of the coupling Cheney described (callers no longer break when you add context). The standard library uses all three.

**Stack traces.** Go errors carry no stack trace, and that surprises everyone coming from Python. `github.com/pkg/errors`, Cheney's package, recorded one on every `Wrap`; its README says it moved into maintenance mode because of the Go 2 error proposals that became Go 1.13's wrapping. The 2019 proposal behind Go 1.13 ("Go 2 Error Inspection") included a `Frame` recorded by `errors.New` and `fmt.Errorf` and an error-formatting API; Go 1.13 shipped `Unwrap`, `Is`, `As` and `%w` only, and frames have not come back. Recording a stack is not free: an error that captured its (shallow) call stack with `runtime.Callers` cost 159 to 184 ns and two allocations here, against 74 to 98 ns for a `%w` wrap and about 1 ns for a sentinel, and the cost grows with stack depth. Teams that want traces add them at the boundary (a logging helper, or a tracing span recording the error) rather than in every error.

This course's position:

1. **Wrap with `%w` inside your module, with a short prefix saying what you were doing.** Translate at the module's edge and at every system boundary: your own sentinel or type for conditions callers act on, `%v` for everything else.
2. **Sentinels for conditions without data, types when the caller needs data, behaviour checks for errors you do not own.** Export each only when a caller has a real decision to make with it, and document it in the doc comment ("returns an error wrapping ErrNotFound if…").
3. **Log at the boundary only, once, with the full chain**, and make it structured (`slog.Error("import skipped a file", "err", err)`). No stack traces in errors; put the request's identity in the log line or the trace span instead.
4. **Accept the verbosity.** Use Pike's techniques where a run of checks repeats, and do not write helpers that hide a `return`.

## When to break the rule

- **`io.EOF` from `Read`.** The `io.EOF` documentation says `Read` must return `EOF` itself, not an error wrapping it, "because callers will test for EOF using ==". The same goes for any sentinel a contract says is returned unwrapped; `err == io.EOF` in a read loop is correct, though `errors.Is` costs little and survives a wrapping reader.
- **A discarded error with a reason.** Google's decisions page, "Handle errors": in the rare case where ignoring an error is correct, such as `(*bytes.Buffer).Write`, which is documented never to fail, say why in a comment.
- **Logging and returning across a boundary that drops errors.** A goroutine with nowhere to send its error, or a callback whose signature returns nothing, must log, because nobody else can. Fix the signature first if you own it.
- **Hot paths.** A parser that fails on most inputs, such as a tokeniser trying alternatives, should return a preallocated sentinel or a bool, not build a `%w` chain it will throw away 70 ns later.
- **Tests.** `t.Fatalf("Load: %v", err)` is the boundary in a test; there is nothing to wrap for.

## How it fails in production

**A 404 becomes a 500 after a refactor that only added context.** Symptom: an endpoint's 5xx rate jumps on a deploy with no functional change, and the new 500s are all for missing records. Diagnosis: someone wrapped an error in the store layer, and a handler somewhere compares with `==` or asserts the type; the diff looks harmless because neither line changed. Fix: `errors.Is` and `errors.AsType` at every comparison, a test that wraps the error before mapping it, and `errorlint` in CI.

**Error volume is a multiple of the failure count.** Symptom: two or three error lines per failed request, alerts tuned to the inflated numbers, and no single line with the whole story. Diagnosis: log-and-return at several layers; search one request ID and the duplicates line up. Fix: delete the inner logs, wrap with context instead, log once at the boundary, and retune the alerts.

**`unexpected EOF` and nothing else.** Symptom: a log line that is the bare text of a standard-library error (`unexpected EOF`, `connection reset by peer`), and a dozen calls that could have produced it. Diagnosis: bare `return err` through every layer, the Python habit of letting the traceback say where. Fix: wrap at each layer with what that layer was doing.

**Internal details in a client's error message.** Symptom: an API response quotes a database constraint name or a file path. Diagnosis: the handler wrote `err.Error()` to the response, and a wrapped message contains every layer below it, the driver's included. Fix: map errors to client messages with `errors.Is` and `errors.AsType`, as `Status` does in the second exercise, and send only messages you wrote; [API and error design](/learn/senior-craft/software-craft/api-and-error-design) covers the full contract.

## What a reviewer flags

- **`err == ErrX`, `switch err`, `err.(*T)` or a type switch on an error.** Fix: `errors.Is`, `errors.AsType` (or `errors.As` before Go 1.26).
- **`strings.Contains(err.Error(), …)`.** Fix: a sentinel or a type the caller can check; Google's best-practices guide forbids matching on error strings.
- **Log and return in the same block.** Fix: return with context; log once where the error is handled.
- **`return err` with no context from a function that does more than one thing.** Fix: `fmt.Errorf("what this step was: %w", err)`.
- **`%w` on a dependency's error at your package's edge.** Fix: translate to your own sentinel, or `%v`.
- **A capitalised message, trailing punctuation, a "failed to" prefix, or a repeat of what the wrapped error says.** Fix: lowercase, no punctuation, name the action, add only what is new (ST1005 catches the first two).
- **`else` after an `if` that returns.** Fix: return early and dedent.
- **An exported function returning a concrete error type, or a typed nil returned as `error`.** Fix: return `error`, and a literal `nil` on success.

## Exercises

```exercise
id: log-once
title: "Fix it: one failure, one log line"
prompt: |
  A nightly job imports order files. When a file has a bad line, the job's
  log gets three lines from three layers, and the one written by the job
  loop, which is the one people read, does not say which file or which line
  went wrong. Make the failure reach the log exactly once, from `ImportAll`,
  with everything in it: the file name, the line number and the cause.

  `ImportFile` should return its error instead of logging it, and the error
  should still let a caller check the cause with `errors.Is`. An empty file
  is still skipped without a log line. Write the messages the way Go error
  strings are written: lowercase, no trailing punctuation, and no "failed
  to" (this exercise forbids it, and staticcheck's ST1005 checks the first
  two).

  Done when the tests pass and the checks are quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"log/slog"
    	"strconv"
    	"strings"
    )

    // ErrEmptyFile is returned, possibly wrapped, for a file with no orders in it.
    var ErrEmptyFile = errors.New("empty file")

    // File is an orders export: one "sku,quantity" line per order.
    type File struct {
    	Name     string
    	Contents string
    }

    // Order is one line of an orders file.
    type Order struct {
    	SKU      string
    	Quantity int
    }

    // Importer reads orders files. Log is where the nightly job reports problems.
    type Importer struct {
    	Log *slog.Logger
    }

    // ImportAll imports every file and returns the orders from the files that
    // parsed. A file that fails is reported and skipped; an empty file is skipped
    // without a report.
    func (im *Importer) ImportAll(files []File) []Order {
    	var all []Order
    	for _, f := range files {
    		orders, err := im.ImportFile(f)
    		if err == ErrEmptyFile {
    			continue
    		}
    		if err != nil {
    			im.Log.Error("Import failed", "err", err)
    			continue
    		}
    		all = append(all, orders...)
    	}
    	return all
    }

    // ImportFile parses every line of f.
    func (im *Importer) ImportFile(f File) ([]Order, error) {
    	text := strings.TrimSpace(f.Contents)
    	if text == "" {
    		return nil, ErrEmptyFile
    	}
    	var orders []Order
    	for i, line := range strings.Split(text, "\n") {
    		o, err := im.parseLine(line)
    		if err != nil {
    			im.Log.Error("Failed to import file", "file", f.Name, "line", i+1, "err", err)
    			return nil, err
    		} else {
    			orders = append(orders, o)
    		}
    	}
    	return orders, nil
    }

    func (im *Importer) parseLine(line string) (Order, error) {
    	sku, qty, ok := strings.Cut(line, ",")
    	if !ok {
    		im.Log.Error("Failed to parse line", "line", line)
    		return Order{}, errors.New("Missing comma.")
    	}
    	n, err := strconv.Atoi(strings.TrimSpace(qty))
    	if err != nil {
    		im.Log.Error("Failed to parse quantity", "value", qty, "err", err)
    		return Order{}, err
    	}
    	return Order{SKU: strings.TrimSpace(sku), Quantity: n}, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"bytes"
    	"errors"
    	"log/slog"
    	"regexp"
    	"strconv"
    	"strings"
    	"testing"
    )

    // importer returns an Importer whose log is captured, one line per record.
    func importer() (*Importer, *bytes.Buffer) {
    	var buf bytes.Buffer
    	h := slog.NewTextHandler(&buf, &slog.HandlerOptions{
    		ReplaceAttr: func(groups []string, a slog.Attr) slog.Attr {
    			if a.Key == slog.TimeKey && len(groups) == 0 {
    				return slog.Attr{} // drop the time so lines are stable
    			}
    			return a
    		},
    	})
    	return &Importer{Log: slog.New(h)}, &buf
    }

    func logLines(buf *bytes.Buffer) []string {
    	return strings.FieldsFunc(buf.String(), func(r rune) bool { return r == '\n' })
    }

    var (
    	good1 = File{Name: "orders-1.csv", Contents: "mug,2\nlamp,1\n"}
    	bad   = File{Name: "orders-2.csv", Contents: "mug,1\nvase,3\nlamp, two\nrug,1\n"}
    	good3 = File{Name: "orders-3.csv", Contents: "rug,4\n"}
    )

    func TestImportsEveryGoodFile(t *testing.T) {
    	im, buf := importer()
    	got := im.ImportAll([]File{good1, good3})
    	if len(got) != 3 {
    		t.Errorf("ImportAll imported %d orders, want 3: %v", len(got), got)
    	}
    	if n := len(logLines(buf)); n != 0 {
    		t.Errorf("log has %d lines, want 0:\n%s", n, buf)
    	}
    }

    func TestOneBadFileIsLoggedExactlyOnce(t *testing.T) {
    	im, buf := importer()
    	got := im.ImportAll([]File{good1, bad, good3})
    	if len(got) != 3 {
    		t.Errorf("ImportAll imported %d orders, want 3 (the bad file is skipped whole): %v", len(got), got)
    	}
    	if n := len(logLines(buf)); n != 1 {
    		t.Errorf("one bad file left %d log lines, want 1:\n%s", n, buf)
    	}
    }

    func TestTheLogLineNamesTheFileTheLineAndTheCause(t *testing.T) {
    	im, buf := importer()
    	im.ImportAll([]File{bad})
    	lines := logLines(buf)
    	if len(lines) != 1 {
    		t.Fatalf("log has %d lines, want exactly 1 with everything in it:\n%s", len(lines), buf)
    	}
    	line := lines[0]
    	for _, want := range []string{"orders-2.csv", "two", "invalid syntax"} {
    		if !strings.Contains(line, want) {
    			t.Errorf("log line does not mention %q:\n%s", want, line)
    		}
    	}
    	if !regexp.MustCompile(`line[ =]3\b`).MatchString(line) {
    		t.Errorf("log line does not name line 3 of the file:\n%s", line)
    	}
    }

    func TestAMissingCommaIsReportedWithItsFileAndLine(t *testing.T) {
    	im, buf := importer()
    	im.ImportAll([]File{{Name: "returns.csv", Contents: "mug,1\nlamp 2\n"}})
    	lines := logLines(buf)
    	if len(lines) != 1 {
    		t.Fatalf("log has %d lines, want 1:\n%s", len(lines), buf)
    	}
    	line := lines[0]
    	if !strings.Contains(line, "returns.csv") || !strings.Contains(line, "comma") {
    		t.Errorf("log line should name the file and say a comma is missing:\n%s", line)
    	}
    	if !regexp.MustCompile(`line[ =]2\b`).MatchString(line) {
    		t.Errorf("log line does not name line 2 of the file:\n%s", line)
    	}
    }

    func TestImportFileReturnsTheErrorWithoutLoggingIt(t *testing.T) {
    	im, buf := importer()
    	_, err := im.ImportFile(bad)
    	if err == nil {
    		t.Fatal("ImportFile(orders-2.csv) returned no error, want one for line 3")
    	}
    	if !errors.Is(err, strconv.ErrSyntax) {
    		t.Errorf("errors.Is(err, strconv.ErrSyntax) = false for %q; keep the cause in the chain with %%w", err)
    	}
    	if !strings.Contains(err.Error(), "orders-2.csv") {
    		t.Errorf("ImportFile error %q does not name the file", err)
    	}
    	if n := len(logLines(buf)); n != 0 {
    		t.Errorf("ImportFile logged %d lines, want 0 (it returns the error; its caller decides):\n%s", n, buf)
    	}
    }

    func TestAnEmptyFileIsSkippedWithoutAReport(t *testing.T) {
    	im, buf := importer()
    	got := im.ImportAll([]File{good1, {Name: "orders-4.csv", Contents: "\n"}})
    	if len(got) != 2 {
    		t.Errorf("ImportAll imported %d orders, want 2", len(got))
    	}
    	if n := len(logLines(buf)); n != 0 {
    		t.Errorf("an empty file left %d log lines, want 0:\n%s", n, buf)
    	}
    	if _, err := im.ImportFile(File{Name: "orders-4.csv"}); !errors.Is(err, ErrEmptyFile) {
    		t.Errorf("ImportFile(empty) = %v, want an error matching ErrEmptyFile", err)
    	}
    }
lints: [ST1005]
forbid:
  - pattern: '(?i)"(?:failed to|unable to|could not|couldn''t)\b'
    message: "\"Failed to\" and its cousins add nothing: an error already says something failed. Name the action instead (\"parse quantity\", \"orders-2.csv: line 3\")."
hints:
  - "Count the places that call `im.Log`. Only the loop in `ImportAll` knows what a bad file means for the job, so it is the only one that should."
  - "Without the inner log lines, the context they carried has to travel in the error: `fmt.Errorf(\"%s: line %d: %w\", f.Name, i+1, err)`. `%w` keeps the cause for `errors.Is`."
  - "If you add context to the empty-file error too, look at how `ImportAll` recognises it."
time_limit_ms: 3000
```

```exercise
id: inspect-through-the-chain
title: "Make it idiomatic: a status mapping that survives wrapping"
prompt: |
  `Status` turns a document store's errors into HTTP statuses, and every test
  passes. It compares with `switch err` and a type assertion, which see only
  the outermost error, and `Read` and `Update` return errors with no context,
  so a log line says `not found` without saying which document. The next
  change adds that context, and the review asks you to make the code ready
  for it:

  - `Read` and `Update` return every error wrapped with what they were doing
    and which document, using `%w` (no bare `return err` or
    `return Doc{}, err`);
  - `Status` recognises `ErrNotFound` with `errors.Is` and the conflict with
    `errors.AsType` or `errors.As`, never `==`, `switch err`, `case
    ErrNotFound` or a type assertion;
  - no `else` after a branch that returns;
  - the sentinel's message follows Go's error-string convention
    (staticcheck's ST1005).

  Done when the tests still pass and the checks are quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"net/http"
    )

    // ErrNotFound is returned when a document does not exist.
    var ErrNotFound = errors.New("Not found.")

    // ConflictError reports an update based on a stale version of a document.
    type ConflictError struct {
    	Current int // the version the store holds now
    }

    func (e *ConflictError) Error() string {
    	return fmt.Sprintf("version conflict: current version is %d", e.Current)
    }

    // Doc is a stored document.
    type Doc struct {
    	Version int
    	Body    string
    }

    // Store keeps documents in memory.
    type Store struct {
    	docs map[string]Doc
    }

    // NewStore returns a store holding docs.
    func NewStore(docs map[string]Doc) *Store {
    	return &Store{docs: docs}
    }

    func (s *Store) get(id string) (Doc, error) {
    	d, ok := s.docs[id]
    	if !ok {
    		return Doc{}, ErrNotFound
    	}
    	return d, nil
    }

    // Read returns the document id.
    func (s *Store) Read(id string) (Doc, error) {
    	d, err := s.get(id)
    	if err != nil {
    		return Doc{}, err
    	}
    	return d, nil
    }

    // Update replaces the body of id, provided nobody has changed it since
    // version base.
    func (s *Store) Update(id string, base int, body string) error {
    	d, err := s.get(id)
    	if err != nil {
    		return err
    	} else if d.Version != base {
    		return &ConflictError{Current: d.Version}
    	} else {
    		s.docs[id] = Doc{Version: base + 1, Body: body}
    		return nil
    	}
    }

    // Status maps an error from Read or Update to an HTTP status and a message
    // that is safe to show the client.
    func Status(err error) (int, string) {
    	switch err {
    	case nil:
    		return http.StatusOK, "ok"
    	case ErrNotFound:
    		return http.StatusNotFound, "no such document"
    	}
    	if c, ok := err.(*ConflictError); ok {
    		return http.StatusConflict, fmt.Sprintf("the document has changed: current version is %d", c.Current)
    	}
    	return http.StatusInternalServerError, "internal error"
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"net/http"
    	"strings"
    	"testing"
    )

    func store() *Store {
    	return NewStore(map[string]Doc{"readme": {Version: 3, Body: "hello"}})
    }

    func TestReadReturnsTheDocument(t *testing.T) {
    	d, err := store().Read("readme")
    	if err != nil || d.Body != "hello" {
    		t.Errorf("Read(%q) = %+v, %v; want the body %q and no error", "readme", d, err, "hello")
    	}
    	if code, _ := Status(err); code != http.StatusOK {
    		t.Errorf("Status(nil) = %d, want %d", code, http.StatusOK)
    	}
    }

    func TestAMissingDocumentIs404(t *testing.T) {
    	_, err := store().Read("nope")
    	if !errors.Is(err, ErrNotFound) {
    		t.Errorf("Read(%q) error = %v; want one that matches ErrNotFound", "nope", err)
    	}
    	if code, msg := Status(err); code != http.StatusNotFound || msg != "no such document" {
    		t.Errorf("Status(%v) = %d, %q; want %d, %q", err, code, msg, http.StatusNotFound, "no such document")
    	}
    }

    func TestUpdatingAMissingDocumentIs404(t *testing.T) {
    	err := store().Update("nope", 1, "x")
    	if code, _ := Status(err); code != http.StatusNotFound {
    		t.Errorf("Status(%v) = %d, want %d", err, code, http.StatusNotFound)
    	}
    }

    func TestAStaleUpdateIs409AndSaysTheCurrentVersion(t *testing.T) {
    	err := store().Update("readme", 2, "stale edit")
    	if c, ok := errors.AsType[*ConflictError](err); !ok || c.Current != 3 {
    		t.Errorf("Update with base 2 returned %v; want a *ConflictError with Current 3", err)
    	}
    	code, msg := Status(err)
    	if code != http.StatusConflict || !strings.Contains(msg, "current version is 3") {
    		t.Errorf("Status(%v) = %d, %q; want %d and a message naming version 3", err, code, msg, http.StatusConflict)
    	}
    }

    func TestAFreshUpdateStoresTheNextVersion(t *testing.T) {
    	s := store()
    	if err := s.Update("readme", 3, "hello, world"); err != nil {
    		t.Fatalf("Update with the current version failed: %v", err)
    	}
    	if d, _ := s.Read("readme"); d.Version != 4 || d.Body != "hello, world" {
    		t.Errorf("after Update, Read = %+v; want version 4 with the new body", d)
    	}
    }

    func TestOtherErrorsAre500EvenWhenTheirTextLooksFamiliar(t *testing.T) {
    	for _, err := range []error{
    		errors.New("template not found"),
    		errors.New("version conflict: current version is 3"),
    	} {
    		if code, msg := Status(err); code != http.StatusInternalServerError || msg != "internal error" {
    			t.Errorf("Status(errors.New(%q)) = %d, %q; want %d, %q", err, code, msg, http.StatusInternalServerError, "internal error")
    		}
    	}
    }
lints: [ST1005]
forbid:
  - pattern: '[!=]=\s*ErrNotFound\b|\bErrNotFound\s*[!=]=|\bcase\s+ErrNotFound\b'
    message: "== and switch compare only the outermost error, so they stop matching once anything wraps ErrNotFound. Use errors.Is."
  - pattern: '\.\(\s*\*ConflictError\s*\)|\.\(type\)'
    message: "A type assertion sees only the outermost error. Use `errors.AsType[*ConflictError](err)` (Go 1.26) or `errors.As`."
  - pattern: '(?m)\breturn\s+(?:Doc\{\},\s*)?err\s*$'
    message: "Return the error with context: what was being done and to which document, wrapped with %w so callers can still inspect it."
  - pattern: '\belse\b'
    message: "Keep the happy path at the left margin: return early, and drop the else."
hints:
  - "`fmt.Errorf(\"read document %s: %w\", id, err)` keeps the text and the cause. Check that the 404 and 409 tests still pass: they will only if `Status` looks through the wrapping."
  - "`if c, ok := errors.AsType[*ConflictError](err); ok { … }` replaces the type assertion and still gives you `c.Current`."
  - "The conflict can be wrapped too: `fmt.Errorf(\"update document %s: %w\", id, &ConflictError{Current: d.Version})`."
time_limit_ms: 3000
```

## Senior signals

- You describe Go error handling as three moves at each call (handle, wrap and return, translate) and can say which one a given line makes and why.
- You treat `%w` as an API decision: wrap what your caller handed you or what you document, translate what is an implementation detail.
- You never compare errors with `==` or assert their type, you know `errors.Is` consults `Is` methods (which is how `ENOENT` matches `fs.ErrNotExist`), and you use `errors.AsType` on Go 1.26 and later.
- You choose between a sentinel, a typed error and a behaviour check by what the caller must decide, and you document which ones a function returns.
- You log an error once, at the boundary that handles it, and push the context into the error so that one line tells the whole story.
- You write messages that read as a chain: lowercase, no punctuation, the action not "failed to", nothing the wrapped error already says.
- You can put numbers on the trade: a returned error costs about a nanosecond, a `%w` wrap tens of nanoseconds and three allocations, a captured stack about twice that, a panic unwound 20 frames hundreds.
- You can map the design onto Rust's: `?` and `From` against an explicit wrap, `source()` against `Unwrap`, and exhaustive `match` against Go's open `default`.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    var ErrNotFound = errors.New("not found")

    func main() {
    	err := fmt.Errorf("get user 7: %v", ErrNotFound)
    	fmt.Println(errors.Is(err, ErrNotFound), err)
    }
    ```
  options: ["Nothing: `%v` with an error does not compile", "`false get user 7: not found`", "`true get user 7: not found`", "`false get user 7: %!v(not found)`"]
  answer: 1
  explanation: >-
    With %v, fmt.Errorf keeps only the text of ErrNotFound; the returned error has no Unwrap method, so errors.Is finds nothing equal to the sentinel and returns false. The text is identical to what %w would produce, which is why this bug survives review. Only %w records the operand as the error's Unwrap result.
- q: |-
    What does this print?

    ```go
    err := errors.Join(ErrA, fmt.Errorf("step 2: %w", ErrB))
    fmt.Println(errors.Is(err, ErrB), errors.Unwrap(err) == nil)
    ```
  options: ["`true true`", "`false true`", "`true false`", "`false false`"]
  answer: 0
  explanation: >-
    A joined error has an Unwrap() []error method, and errors.Is searches the whole tree depth-first, so it finds ErrB inside the second element. errors.Unwrap only calls a method of the form Unwrap() error, which a joined error does not have, so it returns nil. That asymmetry is a reason to use Is and As rather than walking chains with Unwrap.
- q: |-
    `Charge` is called by an HTTP handler that logs every error it maps to a 500. What would a reviewer ask to change first?

    ```go
    func Charge(ctx context.Context, gw Gateway, inv Invoice) error {
    	if err := gw.Charge(ctx, inv); err != nil {
    		slog.Error("Failed to charge invoice", "invoice", inv.ID, "err", err)
    		return fmt.Errorf("Failed to charge invoice %s: %w", inv.ID, err)
    	}
    	return nil
    }
    ```
  options: ["Panic, since a failed charge is an exceptional case", "Return `err` unwrapped, since the log has the context", "Remove the log call and return the wrapped error", "Use `%v` so the gateway's error cannot leak"]
  answer: 2
  explanation: >-
    The function both logs and returns, and its caller logs again, so every failed charge appears twice. Handling an error once means returning it with context and letting the handler, which decides what the failure means, log it once; the message should then lose its capital and its "failed to" (ST1005 flags the capital). Returning err bare drops the invoice ID from the one line that is left, %v only matters if the gateway is an implementation detail callers must not inspect, and a payment failure is an expected outcome, not a bug.
- q: |-
    `LookupUser` is exported by a package that other teams import. What is the concern with this line?

    ```go
    return User{}, fmt.Errorf("lookup user %s: %w", email, err)
    ```
  options: ["Using `%w` with a `*sql.Row` error panics at run time", "Callers can depend on `sql.ErrNoRows`, so the database leaks into the API", "The message includes the email, which ST1005 forbids", "Wrapping hides `sql.ErrNoRows`, so callers cannot detect a missing user"]
  answer: 1
  explanation: >-
    Wrapping makes the wrapped error part of the API, as the Go 1.13 post's "Whether to Wrap" section shows with this exact example: once a caller writes errors.Is(err, sql.ErrNoRows), LookupUser must keep returning that error even after a change of database package. Translate a missing row into the package's own ErrNotFound and wrap other database errors with %v. ST1005 checks capitalisation and punctuation, not content, and %w does not hide the cause; it exposes it.
- q: >-
    An error reaches the log as `load settings: user u-404: not found`. Which pair of message conventions does this chain follow?
  options: ["Each layer names its action, and nothing repeats the layer below", "Each layer adds a full stop, so the boundary can split the chain", "Each layer starts with a verb in the past tense, such as \"failed\"", "Each layer restates the user ID so any one layer can be logged alone"]
  answer: 0
  explanation: >-
    "load settings" is what LoadSettings was doing; "user u-404" is added once, by Get, which knows the user, so LoadSettings does not repeat it; the sentinel says what went wrong. Messages are concatenated, so a repeated ID or a "failed to" prefix compounds at every layer, and punctuation would land mid-sentence.
- q: >-
    A Rust library adds a variant to a public error enum that is not #[non_exhaustive]; a Go library adds a new sentinel error. What happens to downstream code that branches on the error?
  options: ["Neither changes, because both languages treat error sets as open", "Both fail to compile until every branch handles the new error", "Rust's exhaustive matches stop compiling; Go's switch falls into default", "Rust compiles unchanged; Go reports an unhandled sentinel at vet time"]
  answer: 2
  explanation: >-
    A match on an exhaustive Rust enum must list every variant, so the new one is a compile error at every match, which is why adding a variant is a breaking change without #[non_exhaustive]. Go's errors form an open set: errors.Is checks are a chain of conditions with a default, and no tool knows the list of errors a function returns, so the new failure is silently handled as "anything else".
```
