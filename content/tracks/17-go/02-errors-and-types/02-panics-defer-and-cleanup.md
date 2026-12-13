---
slug: panics-defer-and-cleanup
title: "Panics, defer and cleanup: what runs when a function returns, and what a panic is for"
description: What defer does precisely and what it costs since open-coded defers, the defer-in-a-loop leak and the Go 1.22 loop change, closing resources on write paths without losing Close's error, what a panic does to a goroutine and a process, when panicking is right, where recover belongs and what it cannot restore, and the exits and fatal errors no defer survives.
minutes: 55
difficulty: medium
tags: [go, golang, defer, panic, recover, cleanup, errors-join, resources, languages]
---
A nightly job writes each batch of orders to its own file. In Python the cleanup is a `with` block, and nobody thinks about it again:

```python
def export_all(directory, batches):
    for batch in batches:
        with open(os.path.join(directory, batch.name), "w") as f:
            for row in batch.rows:
                f.write(row + "\n")
```

The `with` closes each file at the end of its iteration, and if the close fails (the buffered rows could not be flushed) it raises. The Go port in the first month looks like this; `defer` is the nearest thing Go has to `with`, so it goes where `with` was:

```go
func ExportAll(dir string, batches []Batch) error {
	for _, b := range batches {
		f, err := os.Create(filepath.Join(dir, b.Name))
		if err != nil {
			return err
		}
		defer f.Close() // like `with`: but it runs when ExportAll returns
		w := bufio.NewWriter(f)
		defer w.Flush()
		for _, row := range b.Rows {
			if _, err := w.WriteString(row + "\n"); err != nil {
				return err
			}
		}
	}
	return nil
}
```

It passes a test with three batches. With 100 batches and the file-descriptor limit set to 64 (`ulimit -n 64`; containers often run with a few thousand, and a large export reaches it), it fails halfway:

```text
open /tmp/export994520053/batch-059.csv: too many open files
```

A Go reviewer leaves two comments. First, a deferred call runs when the *function* returns, not when the loop iteration ends, so every file stays open until the last batch is written: 59 were open when the 60th could not be. Second, `f.Close()` and `w.Flush()` return errors and both are thrown away, so a write that only fails when the data reaches the disk is reported as success. Python's `with` ties cleanup to a block and raises on failure; Go's `defer` ties it to a function and, used this way, swallows the failure. Both comments come from not knowing exactly what `defer` does.

This lesson is the mechanism and the conventions around it: `defer`, then `panic` and `recover`, and the exits that skip both. It continues [errors are values](/learn/go/errors-and-types/errors-are-values), and [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) has the one-paragraph version.

## What `defer` does, precisely

The Go specification's section "Defer statements" fixes three rules:

1. **The call's function value and arguments are evaluated when the `defer` statement executes**, and saved. The call itself is not made.
2. **Deferred calls run immediately before the surrounding function returns, in reverse order**: last deferred, first run. "Returns" includes a `return` statement, falling off the end, and the goroutine panicking.
3. **After a `return` statement sets the result parameters**, the deferred calls run, so a deferred closure can read and change *named* results before the caller sees them.

One program exercises all three:

```go
func status() (code int) {
	defer func() { code *= 10 }() // runs after `return` has set code
	code = 4
	return code + 1
}

func main() {
	n := 1
	defer fmt.Println("deferred Println, argument evaluated at the defer: n =", n)
	defer func() { fmt.Println("deferred closure, reads n when it runs: n =", n) }()
	n = 3
	fmt.Println("status() =", status())
}
```

```text
status() = 50
deferred closure, reads n when it runs: n = 3
deferred Println, argument evaluated at the defer: n = 1
```

| Step | Statement | What is saved or run | `n` | `code` |
|---|---|---|---|---|
| 1 | `defer fmt.Println(…, n)` | `Println` with its arguments, `n` copied now | 1 | |
| 2 | `defer func() {…}()` | the closure; it captures the variable `n`, not its value | 1 | |
| 3 | `n = 3` | | 3 | |
| 4 | `status()`: `defer func() { code *= 10 }()` | the closure, capturing the result variable | 3 | 0 |
| 5 | `code = 4`; `return code + 1` | `return` assigns 5 to `code` | 3 | 5 |
| 6 | `status` returns: its deferred closure runs | `code` becomes 50; the caller sees 50 | 3 | 50 |
| 7 | `main` returns: deferred calls run, last first | the closure prints `n = 3`, then `Println` prints its saved `n = 1` | 3 | |

Every surprise people hit with `defer` is one of these rules applied to a case they did not expect.

**Arguments are evaluated early.** A latency log line written as `defer log.Printf("took %v", time.Since(start))` computes `time.Since` at the `defer` statement:

```text
handleWrong took 140ns
handleRight took 50.475123ms
```

The first is the habit; the second wraps the call in a closure, `defer func() { log.Printf("handleRight took %v", time.Since(start)) }()`, so `time.Since` runs at return. The same rule makes `defer mu.Unlock()` correct (the receiver `mu` is evaluated once, at the `defer`) and makes `defer fmt.Println(err)` print the `err` of that moment, usually `nil`.

**A defer in a loop waits for the function.** That is the opening's leak, and the fix is to give each iteration a function of its own to return from. Move the body into a function (`exportOne(dir, b)`), and its `defer f.Close()` runs at the end of each batch. A function literal called in place, `func() { … }()`, does the same in a pinch, but a named function is easier to read and to test. Nothing warns you: `go vet` and staticcheck were silent on the opening, even with every staticcheck check enabled, including SA9001, "Defers in range loops may not run when you expect them to".

**The loop variable changed in Go 1.22, and the defer did not.** Before Go 1.22, a `for` loop's variables were created once and updated by each iteration; since 1.22 each iteration gets new ones (the release notes give the reason as avoiding accidental sharing bugs). It matters to a deferred *closure*:

```go
func closeAll(names []string) {
	for _, name := range names {
		defer func() { fmt.Println("closing", name) }()
	}
	fmt.Println("all opened")
}
```

Compiled with Go 1.21's semantics (a `//go:build go1.21` line sets one file's language version) and with Go 1.27's:

```text
all opened
closing c.csv
closing c.csv
closing c.csv
```

```text
all opened
closing c.csv
closing b.csv
closing a.csv
```

So 1.22 fixed closures that captured the shared variable; `defer fmt.Println("closing", name)` was always right, because its argument is copied at the `defer`. It fixed nothing about timing: all three calls still wait until `closeAll` returns. The semantics follow the `go` line in `go.mod`, so a module still declaring `go 1.21` keeps the old behaviour on a new toolchain.

## What a defer costs

"Don't use `defer` in hot code" was true once: each `defer` allocated a record and the runtime walked a list at return. Go 1.14's release notes say most uses of `defer` now incur almost zero overhead compared to calling the deferred function directly. The compiler *open-codes* the defer: it sets a bit when the `defer` statement runs and, at each return, calls the deferred function inline if the bit is set. Measured on this lesson's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2), an uncontended `sync.Mutex` increment, six runs of `testing.Benchmark`:

| Variant | Time per call | Allocations |
|---|---|---|
| `mu.Lock(); n++; mu.Unlock()` | 7.8–9.9 ns | 0 |
| `mu.Lock(); defer mu.Unlock(); n++` | 8.8–10.7 ns | 0 |
| The same `defer` inside a `for` loop | 20.8–23.8 ns | 1 |

The compiler reports its choice with `-gcflags=-d=defer`:

```text
./defer_cost.go:27:2: open-coded defer
./defer_cost.go:38:3: heap-allocated defer
```

In the Go 1.27 compiler's source, a function loses open-coding when a `defer` is inside a loop, when it has more than eight defers, when its returns multiplied by its defers exceed 15, or when it is built with the race detector or without optimisations. The ordinary case, one or two defers at the top of a function, costs about a nanosecond. Use `defer` for every unlock, close and cancel, and measure before removing one.

## Cleanup that cannot lose an error

`defer` is how Go writes `finally`, and each resource has an idiom. Here they are in one function:

```go
// skuPattern is compiled once, at program start. A typo in the literal is a
// bug in this file, so MustCompile panics, before the first request is served.
var skuPattern = regexp.MustCompile(`^[A-Z]{2,4}-[0-9]{1,6}$`)

// Prices returns the price in cents of every valid SKU.
func Prices(ctx context.Context, db *sql.DB) (map[string]int, error) {
	ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel() // releases the timer even when the query finishes early

	rows, err := db.QueryContext(ctx, "SELECT sku, cents FROM prices")
	if err != nil {
		return nil, fmt.Errorf("query prices: %w", err)
	}
	defer rows.Close() // frees the connection on every return below

	prices := make(map[string]int)
	for rows.Next() {
		var sku string
		var cents int
		if err := rows.Scan(&sku, &cents); err != nil {
			return nil, fmt.Errorf("scan price: %w", err)
		}
		if skuPattern.MatchString(sku) {
			prices[sku] = cents
		}
	}
	if err := rows.Err(); err != nil { // why the loop stopped: the end, or a failure
		return nil, fmt.Errorf("read prices: %w", err)
	}
	return prices, nil
}
```

- **`defer cancel()`** right after `context.WithTimeout`. `go vet`'s `lostcancel` check reports a cancel function that is not called on every path.
- **`defer rows.Close()`** after checking the query's error (closing a nil `rows` would panic), and **`rows.Err()`** after the loop: `Rows.Next` returns false both at the end and on a failure, and its documentation says `Err` distinguishes the two. Skip it and a dropped connection mid-result looks like a short, successful read.
- **`defer mu.Unlock()`** on the line after `Lock`, so that no return path, and no panic, leaves the mutex held.
- **`t.Cleanup`** in tests: a helper that opens a resource registers `t.Cleanup(func() { db.Close() })`, and the testing package runs cleanups after the test and its subtests, last added first called; this track's testing module covers it.

### Reads can ignore `Close`; writes cannot

`defer f.Close()` with its error dropped is fine for a file you only read: once you have the bytes, nothing is lost if closing fails. A write path is different. The Linux `close(2)` manual page, "Dealing with error returns from close()", warns that errors from earlier writes may be reported only by the final close, and that ignoring them "may lead to silent loss of data", especially on NFS and with disk quotas. In Go the risk is larger than the kernel's, because so many writers buffer: `bufio.Writer` writes on `Flush`, `gzip.Writer` writes its final block and trailer on `Close` and `zip.Writer` its central directory, and object-store upload writers commit the object on `Close`. A gzip report written to a disk that fills up after 16 bytes:

```go
func writeReport(w io.Writer, rows []string) error {
	zw := gzip.NewWriter(w)
	defer zw.Close() // the error that matters is dropped here
	for _, r := range rows {
		if _, err := io.WriteString(zw, r+"\n"); err != nil {
			return err
		}
	}
	return nil
}

func writeReportChecked(w io.Writer, rows []string) (err error) {
	zw := gzip.NewWriter(w)
	defer func() { err = errors.Join(err, zw.Close()) }()
	for _, r := range rows {
		if _, err := io.WriteString(zw, r+"\n"); err != nil {
			return err
		}
	}
	return nil
}
```

```text
writeReport:        err=<nil>, 15 bytes on disk
writeReportChecked: err=no space left on device, 15 bytes on disk
true
```

Every `Write` succeeded, because gzip only buffered; the failure came from `Close`. The first version reports success for a 15-byte file that is not a valid gzip stream. The second uses the third rule of `defer`: a named result `err`, and a deferred closure that joins `Close`'s error to whatever the function was already returning. `errors.Join` (Go 1.20) drops `nil`s, so the result is `nil` when both are, the close error when only it failed, and both when both failed, each still visible to `errors.Is` (the `true` on the last line). Before Go 1.20 the idiom was `if cerr := zw.Close(); cerr != nil && err == nil { err = cerr }`, which keeps only the first error.

The other accepted shape closes explicitly on the success path and keeps a deferred `Close` as a safety net for the early returns: `defer f.Close()` near the top and `return f.Close()` at the end. It reads more plainly, and the second `Close` of an `*os.File` returns an "already closed" error that the defer discards. It depends on `Close` being safe to call twice, which `*os.File` is and an arbitrary `io.WriteCloser` need not be; the `errors.Join` form calls `Close` exactly once. For files whose contents must survive a crash, neither is enough: call `f.Sync()` before closing, which is what `close(2)` recommends to "a careful programmer". The first exercise builds the `errors.Join` form for a loop of uploads.

## `panic`: what it does to a goroutine and a process

A panic is started by `panic(v)` or by the runtime: an index out of range, a nil map write, a nil pointer dereference, a failed type assertion, a send on a closed channel. The specification's section "Handling panics" describes what follows: the current function stops, its deferred calls run, then its caller's, and so on up the goroutine's stack. If no deferred call recovers, the program terminates and reports the panic value. Since Go 1.21, `panic(nil)` panics with a `*runtime.PanicNilError`, so a recovered value is never `nil`.

"The program terminates" means every goroutine, not just the one that panicked:

```go
func refreshCache(prices map[string]int) {
	prices["mug"] = 12 // bug: prices is nil when the config has no cache section
}

func main() {
	defer func() {
		if p := recover(); p != nil { // never runs: the panic is not in main's goroutine
			fmt.Println("recovered in main:", p)
		}
	}()
	go refreshCache(nil)
	time.Sleep(100 * time.Millisecond) // main is busy serving requests
	fmt.Println("main finished")
}
```

```text
panic: assignment to entry in nil map

goroutine 7 [running]:
main.refreshCache(...)
	/…/goroutine_panic.go:11
created by main.main in goroutine 1
	/…/goroutine_panic.go:20 +0x3b
exit status 2
```

`main` never printed and its deferred calls never ran. A panic unwinds only its own goroutine, and a `recover` can stop it only from a deferred call on that goroutine's stack. In a server, one background goroutine's nil map write ends every in-flight request on the instance. Python is the opposite, and the difference is worth stating plainly: an exception in a Python thread prints a traceback, that thread ends, and the process keeps going.

## What a panic is for

The canon agrees, in three places:

- Go Code Review Comments, "Don't Panic": don't use panic for normal error handling; use `error` and multiple return values.
- Effective Go, "Panic": real library functions should avoid `panic`; if the problem can be masked or worked around, let the program keep running. Its one counterexample is initialisation: a library that truly cannot set itself up may panic.
- Google's best-practices guide, "When to panic": the standard library panics on API misuse, as `reflect` does when a value is used as the wrong kind, the way the language panics on an out-of-range index; tests and review should catch these before production. (`sync.WaitGroup` panics on a negative counter for the same reason.)

The test from the Rust track's [errors as values](/learn/rust/errors-and-types/errors-as-values) works unchanged: a panic is a bug report, so ask who fixes the bug. If the fix is in this code (an index computed wrong, a map never initialised, a state the type should have made impossible), panic. If the fix is in the input, the configuration, the network or another service, return an error. A port number from a request is input; a regular expression written in your source is not.

The Python habit is "exceptions for everything": a `mustPort(s)` helper that panics on a bad value, called while handling a request, so that the panic stands in for `raise ValueError`. In Go that turns a 400 into a dropped connection, as the next section shows. The second exercise unwinds a parser written in that style.

**`Must` for initialisation.** `regexp.MustCompile` and `template.Must` panic instead of returning an error, and the `regexp` documentation gives the reason: it simplifies safe initialisation of global variables. The input is a literal in your source, so failing to compile it is a bug, and a panic during package initialisation fails at start-up, before the first request. Google's style decisions, "Must functions", name the convention (`MustXYZ`) and the limit: call them early in program start-up, not on user input. A `MustParse` called on a value from a request is the `mustPort` habit with a respectable name.

## `recover` belongs at a boundary

`recover()` returns the panic value and stops the unwinding, but only when it is called directly by a deferred function; anywhere else it returns `nil` (the specification's "Handling panics" again). So it only works in a defer, and the function whose defer recovers returns normally, with whatever its named results hold. That makes it a tool for one shape of code, a *boundary* between independent units of work, where one unit's bug can be contained without stopping the others:

- **An HTTP server, per request.** The `http.Handler` documentation describes what `net/http` does: if `ServeHTTP` panics, the server assumes the effect was isolated to the active request, recovers, logs a stack trace to the server's error log, and closes the connection (or resets the HTTP/2 stream). Panicking with `http.ErrAbortHandler` aborts the response without the log.
- **A worker pool, per job.** Effective Go's "Recover" section shows `safelyDo`, which recovers in each worker goroutine so that one failed job does not kill the others.
- **A plugin boundary**, where you run code you did not write and cannot fix.

Here is `net/http`'s own recovery, against a handler with a nil map bug (stack trimmed after its first frames), and then the same handler behind a middleware:

```text
server log: http: panic serving 127.0.0.1:39208: assignment to entry in nil map
goroutine 20 [running]:
net/http.(*conn).serve.func1()
	/…/net/http/server.go:1939 +0xbb
… (fourteen more lines of stack)
client: Get "http://127.0.0.1:47821/raw/prices?sku=mug": EOF
level=ERROR msg="handler panicked" method=GET path=/safe/prices panic="assignment to entry in nil map"
client: 500 Internal Server Error internal error
```

The client of the raw handler sees `EOF`, not a status, and the server's log line is unstructured text on the server's error log, which many services do not route anywhere. The middleware turns the panic into a 500 and one structured log record for that request:

```go
// recoverer is the boundary: a panic in one request becomes a 500 and one log
// record for that request. http.ErrAbortHandler is net/http's own signal, so
// it is passed on.
func recoverer(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		defer func() {
			p := recover()
			if p == nil {
				return
			}
			if p == http.ErrAbortHandler {
				panic(p)
			}
			slog.Error("handler panicked", "method", r.Method, "path", r.URL.Path,
				"panic", p, "stack", string(debug.Stack()))
			http.Error(w, "internal error", http.StatusInternalServerError)
		}()
		next.ServeHTTP(w, r)
	})
}
```

Two rules are visible in it. **Re-panic what you do not own**: `http.ErrAbortHandler` is a deliberate signal to the server, so the middleware passes it on. **Never recover silently**: the panic value and the stack go into the log, because a recovered panic is still a bug someone has to fix. (If the handler had already written part of the response, the status has been sent and `http.Error` cannot change it.)

### What `recover` cannot restore

Recovering stops the unwinding; it does not undo what the panicking code had half done. A ledger whose `Transfer` debits one account, then panics before crediting the other, behind a boundary that recovers:

```go
func (l *Ledger) Transfer(from, to, amount int) {
	l.mu.Lock()
	l.balances[from] -= amount
	l.balances[to] += amount // panics when to is out of range, after the debit
	l.mu.Unlock()
}
```

```text
request panicked: runtime error: index out of range [2] with length 2
fatal error: all goroutines are asleep - deadlock!
```

`Unlock` never ran, so the next caller of `Total` blocked forever; in a server, with other goroutines alive, there is no deadlock report, just every request that touches the ledger hanging. With `defer l.mu.Unlock()` the lock is released and the program continues, with a ledger whose balances sum to 120 instead of 150:

```text
request panicked: runtime error: index out of range [2] with length 2
total: 120
```

This is why Google's best-practices guide ("Program checks and panics") tells you to resist recovering panics to avoid crashes: the further you are from the panic, the less you know about the state of the program. A boundary recover is safe only for work whose state dies with it: a request's own variables, a job's own inputs. If the panic may have run while holding shared state, crashing and restarting is the honest answer. Rust's `Mutex` makes the same point structurally: a panic while holding the lock *poisons* it, and every later `lock()` returns an error (the Rust lesson shows the same half-done transfer). Go's `sync.Mutex` has no such memory; the discipline is yours.

### Panics as control flow, inside one package

There is one accepted use of panic for ordinary failures: deep inside a recursive parser or encoder, where threading an error through every call adds code without adding information. The rule, in Effective Go's "Recover" and in Google's "When to panic", is that the panic never crosses the package's API. `encoding/json` does this in Go 1.27's `encode.go`: the encoder panics with a private `jsonError` type, and the method behind `Marshal` recovers it:

```go
func (e *encodeState) marshal(v any, opts encOpts) (err error) {
	defer func() {
		if r := recover(); r != nil {
			if je, ok := r.(jsonError); ok {
				err = je.error
			} else {
				panic(r)
			}
		}
	}()
	e.reflectValue(reflect.ValueOf(v), opts)
	return nil
}
```

`go/parser` does the same with a private `bailout` type. Both check the panic's type and re-panic anything else, so a genuine bug (a nil dereference inside the encoder) still crashes with its own stack instead of becoming a confusing JSON error. Without that type check, the pattern swallows bugs, which is what the second exercise's starter does.

## Exits that skip deferred calls, and one that does not

`os.Exit` ends the process immediately; its documentation says deferred functions are not run. `log.Fatal` is `Print` followed by `os.Exit(1)`. So a `log.Fatal` anywhere but the top of `main` skips every deferred flush, close and unlock above it:

```text
2026/12/13 01:01:19 upload report: connection refused
exit status 1
```

The program had written `exported 3 batches` to a `bufio.Writer` whose deferred `Flush` never ran, so the line is gone. The convention that avoids this is a `run` function that returns an error, and a `main` of four lines that prints it and calls `os.Exit(1)`: every defer inside `run` has executed by then. With it, the same program prints both lines and exits with status 1. `log.Fatal` belongs in `main` only, and Google's decisions page ("Don't panic") says the same of its `log.Exit` within package main and initialisation code. A library that calls `log.Fatal` takes the decision away from every program that imports it.

`runtime.Goexit` is the opposite case: it ends the calling goroutine *and runs its deferred calls* (and `recover` returns `nil` in them, since it is not a panic). It is how `t.FailNow` and `t.Fatal` stop a test, which is why their documentation requires calling them from the test's own goroutine: from any other goroutine they end that goroutine, not the test.

## Failures `recover` cannot catch

Some failures are not panics. The runtime reports them as `fatal error` and exits with status 2 without running deferred calls, so a `recover` never sees them. Each of these was produced by a program whose `main` deferred a `recover`:

```text
fatal error: concurrent map writes
```

```text
runtime: goroutine stack exceeds 1048576-byte limit
fatal error: stack overflow
```

```text
runtime: out of memory: cannot allocate 8589934592-byte block (3866624 in use)
fatal error: out of memory
```

(The stack limit was lowered with `debug.SetMaxStack` to fail quickly; the default on 64-bit systems is 1 GB. The allocation ran under `ulimit -v`.) The map case is the one that reaches production: two goroutines writing one map without a lock, detected by the runtime on a best-effort basis and fatal by design. A recovering boundary is therefore not a safety net for data races; the race detector and a mutex are, and the lesson on [sharing memory safely](/learn/go/concurrency/sharing-memory-safely) covers both.

## The same split in Rust

Rust draws the line between bugs and failures in the same place (`panic!` against `Result`, as [errors as values](/learn/rust/errors-and-types/errors-as-values) sets out) and differs in where cleanup is tied:

| | Rust | Go |
|---|---|---|
| Cleanup is tied to | Scope: `Drop` runs when a value goes out of scope, block by block | Function return: `defer` runs when the function returns |
| The loop case | A `File` opened in a loop body is closed at the end of each iteration | A `defer` in a loop waits for the function, as in the opening |
| Close errors | Ignored by `Drop`: `File`'s documentation says so and points to `sync_all`; `BufWriter`'s says to call `flush` before dropping | Returned by `Close`; ignored only if you drop them, which a bare `defer f.Close()` does |
| A panic in a task or goroutine | Ends that thread; Tokio catches a task's panic and returns it from the `JoinHandle` | Ends the process unless that goroutine recovers |
| Catching a panic | `catch_unwind`, not for general use; nothing to catch under `panic = "abort"` | `recover` in a deferred call; always available |
| A lock held during a panic | Poisoned: later `lock()` calls return `Err` | Stays locked without `defer`, or unlocked with the invariant broken |
| Cost of a caught panic (this machine) | about 1.4 µs for `catch_unwind`, panic hook silenced | 122–132 ns for `panic` and `recover` one frame up |

Each language made one thing automatic and left another to you. Rust's scope-based `Drop` cannot leak the opening's file descriptors, but it cannot report a close error either, so a careful Rust program calls `flush` or `sync_all` explicitly, which is the Go write-path idiom in another form. Go's `defer` can report the close error through a named result, and leaves the scope to you.

## What the community settled on, and where it still argues

Settled: errors for anything the input can cause, panics for bugs; `defer` for every unlock, close and cancel, placed right after the acquisition; no `log.Fatal` or `os.Exit` outside `main`; `Must` only at initialisation; panic-and-recover inside a package only behind a type check, never across its API. Two arguments are live.

**Should a server recover panics at all?** `net/http` does, per request. Google's best-practices guide calls that a historical mistake in the view of experienced Go engineers, and recommends monitoring and fixing panics over recovering them, because a recovered panic may leave locks held or state corrupted, as the ledger did. The opposing view, common in services with many independent requests, is that one request's nil dereference should not end a thousand others, and that a crash loop is a worse outage than one failed request. This course's position: recover at request and job boundaries in services, log the panic with its stack as an error that pages someone, and never let a recovered panic continue past shared state; if the panic could have happened while holding a lock or mid-update of shared data, crash.

**`Close` on the write path.** Some teams want `defer func() { err = errors.Join(err, f.Close()) }()` everywhere; others find named results and deferred assignments too clever, and write an explicit `return f.Close()` with a deferred safety net. Both are correct for `*os.File`; the `errors.Join` form is correct for any `io.WriteCloser`, which is why this course prefers it in code that takes an interface.

## When to break the rule

- **Panic on API misuse** in a library, as the standard library does: a nil function passed where one is required, a negative count. These are the caller's bugs, and an error return would be ignored as often as checked.
- **`log.Fatal` in a short command-line tool** that holds nothing to clean up. The moment it buffers output or holds a lock file, use `run`.
- **A manual `Unlock` before slow work.** If a function must release a lock before a network call, unlock explicitly rather than holding it until return; keep the critical section a small function with its own `defer` if you can.
- **Panics in tests and examples**, where a crash with a stack is the most useful report.

## How it fails in production

**`too many open files` from a batch job that ran fine in testing.** Symptom: the job fails partway, only on large inputs, with `EMFILE`; the process's open file count (`ls /proc/<pid>/fd | wc -l`) climbs with each item. Diagnosis: a `defer Close()` inside a loop. Fix: one function per item, so each item's defers run when it is done.

**Silent data loss on writes.** Symptom: truncated or corrupt files (or missing objects) with no error in the logs, often on NFS, near a quota, or with compression. Diagnosis: `defer w.Close()` with its error ignored on a writer that buffers or commits on close. Fix: a named result and `errors.Join(err, w.Close())`, and `Sync` where durability matters.

**One bad message restarts every pod.** Symptom: a crash loop across the fleet, a `panic:` and a goroutine dump in each container's last log lines, all at the same queue offset. Diagnosis: a background consumer goroutine with no recover hit a bug on one input; every restart reads the same message. Fix: fix the bug; recover per message at the consumer's boundary, log it with the stack, and send the message to a dead-letter queue so the rest can proceed.

**Every request hangs after one panic.** Symptom: latency goes to the timeout for one endpoint while others are healthy; a goroutine dump shows hundreds of goroutines in `sync.Mutex.Lock` on the same lock. Diagnosis: a recovered panic happened between `Lock` and a manual `Unlock`. Fix: `defer mu.Unlock()`, and the question the ledger raises: whether recovering there was safe at all.

## What a reviewer flags

- **`defer` inside a loop.** Fix: a function per iteration.
- **`defer w.Close()` on a writer, error ignored.** Fix: a named result and `errors.Join`, or an explicit checked `Close` on the success path.
- **`defer` with an argument computed now that should be computed later** (`time.Since`, an `err`). Fix: wrap the call in a closure.
- **A missing `rows.Err()` after a `rows.Next()` loop.** Fix: check it.
- **`Unlock`, `Close` or `cancel` called by hand on several return paths.** Fix: `defer`, right after acquiring.
- **`panic` for input, configuration or network failures.** Fix: return an error.
- **`recover` that discards the value or the stack**, or recovers around shared-state mutation. Fix: log both, at a boundary, or let it crash.
- **A `go` statement whose goroutine can panic with no recover in it, running work that should not end the process.** Fix: recover inside that goroutine.
- **`log.Fatal` or `os.Exit` outside `main`.** Fix: return the error; let `main` decide.

## Exercises

```exercise
id: export-without-losing-writes
title: "Fix it: an export that holds every upload open and loses failed ones"
prompt: |
  `ExportAll` writes each batch to its own destination, such as an
  object-store upload, which commits the data only when it is closed and
  reports a failed upload from `Close`. The deferred `Close` inside the loop
  keeps every destination open until the whole export ends, and it throws
  `Close`'s error away, so a rejected upload is reported as success.

  Fix both: each destination must be closed, exactly once, before the next
  one is opened, and a failed `Close` must make `ExportAll` fail with an
  error that names the batch and still matches the close error with
  `errors.Is`. When a write fails and then the close fails too, the error
  must match both. `ExportAll` still stops at the first batch that fails.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"fmt"
    	"io"
    )

    // Batch is a named set of rows to export.
    type Batch struct {
    	Name string
    	Rows []string
    }

    // Opener creates the destination for one batch. Like a file on a network
    // filesystem or an object-store upload, a destination may only report that
    // a write failed when it is closed.
    type Opener func(name string) (io.WriteCloser, error)

    // ExportAll writes each batch to its own destination, one row per line, and
    // stops at the first batch that fails.
    func ExportAll(open Opener, batches []Batch) error {
    	for _, b := range batches {
    		w, err := open(b.Name)
    		if err != nil {
    			return fmt.Errorf("export %s: %w", b.Name, err)
    		}
    		defer w.Close()
    		for _, row := range b.Rows {
    			if _, err := io.WriteString(w, row+"\n"); err != nil {
    				return fmt.Errorf("export %s: %w", b.Name, err)
    			}
    		}
    	}
    	return nil
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"io"
    	"strings"
    	"testing"
    )

    var (
    	errQuota = errors.New("upload rejected: quota exceeded")
    	errReset = errors.New("connection reset")
    )

    // store is a fake destination store. A destination's contents are committed
    // only when Close succeeds, as with an object-store upload.
    type store struct {
    	open, maxOpen int
    	closes        map[string]int
    	committed     map[string]string
    	failWrite     map[string]error // a destination whose writes fail
    	failClose     map[string]error // a destination whose Close fails
    }

    func newStore() *store {
    	return &store{
    		closes:    map[string]int{},
    		committed: map[string]string{},
    		failWrite: map[string]error{},
    		failClose: map[string]error{},
    	}
    }

    type dest struct {
    	s    *store
    	name string
    	buf  strings.Builder
    }

    func (s *store) Open(name string) (io.WriteCloser, error) {
    	s.open++
    	s.maxOpen = max(s.maxOpen, s.open)
    	return &dest{s: s, name: name}, nil
    }

    func (d *dest) Write(p []byte) (int, error) {
    	if err := d.s.failWrite[d.name]; err != nil {
    		return 0, err
    	}
    	return d.buf.Write(p)
    }

    func (d *dest) Close() error {
    	d.s.closes[d.name]++
    	if d.s.closes[d.name] > 1 {
    		return fmt.Errorf("%s: already closed", d.name)
    	}
    	d.s.open--
    	if err := d.s.failClose[d.name]; err != nil {
    		return err
    	}
    	d.s.committed[d.name] = d.buf.String()
    	return nil
    }

    func batches(n int) []Batch {
    	var bs []Batch
    	for i := range n {
    		bs = append(bs, Batch{Name: fmt.Sprintf("b%02d.csv", i), Rows: []string{"sku,qty", fmt.Sprintf("mug,%d", i)}})
    	}
    	return bs
    }

    func TestExportsEveryBatch(t *testing.T) {
    	s := newStore()
    	if err := ExportAll(s.Open, batches(3)); err != nil {
    		t.Fatalf("ExportAll: %v", err)
    	}
    	for i := range 3 {
    		name := fmt.Sprintf("b%02d.csv", i)
    		want := fmt.Sprintf("sku,qty\nmug,%d\n", i)
    		if got := s.committed[name]; got != want {
    			t.Errorf("%s committed %q, want %q", name, got, want)
    		}
    	}
    }

    func TestKeepsAtMostOneDestinationOpen(t *testing.T) {
    	s := newStore()
    	if err := ExportAll(s.Open, batches(50)); err != nil {
    		t.Fatalf("ExportAll: %v", err)
    	}
    	if s.maxOpen != 1 {
    		t.Errorf("up to %d destinations were open at once, want 1: each batch should be closed before the next is opened", s.maxOpen)
    	}
    }

    func TestClosesEveryDestinationExactlyOnce(t *testing.T) {
    	s := newStore()
    	if err := ExportAll(s.Open, batches(5)); err != nil {
    		t.Fatalf("ExportAll: %v", err)
    	}
    	for name, n := range s.closes {
    		if n != 1 {
    			t.Errorf("%s closed %d times, want 1", name, n)
    		}
    	}
    	if s.open != 0 {
    		t.Errorf("%d destinations left open, want 0", s.open)
    	}
    }

    func TestReportsAFailedClose(t *testing.T) {
    	s := newStore()
    	s.failClose["b01.csv"] = errQuota
    	err := ExportAll(s.Open, batches(3))
    	if !errors.Is(err, errQuota) {
    		t.Fatalf("ExportAll = %v, want an error matching %q: b01.csv was never stored", err, errQuota)
    	}
    	if !strings.Contains(err.Error(), "b01.csv") {
    		t.Errorf("error %q does not name the batch that failed", err)
    	}
    	if _, ok := s.committed["b02.csv"]; ok {
    		t.Errorf("b02.csv was exported after b01.csv failed, want ExportAll to stop at the first failure")
    	}
    }

    func TestAFailedWriteStillClosesTheDestination(t *testing.T) {
    	s := newStore()
    	s.failWrite["b00.csv"] = errReset
    	err := ExportAll(s.Open, batches(2))
    	if !errors.Is(err, errReset) {
    		t.Fatalf("ExportAll = %v, want an error matching %q", err, errReset)
    	}
    	if n := s.closes["b00.csv"]; n != 1 {
    		t.Errorf("b00.csv closed %d times after a failed write, want 1", n)
    	}
    	if s.open != 0 {
    		t.Errorf("%d destinations left open, want 0", s.open)
    	}
    }

    func TestReportsBothFailuresWhenWriteAndCloseFail(t *testing.T) {
    	s := newStore()
    	s.failWrite["b00.csv"] = errReset
    	s.failClose["b00.csv"] = errQuota
    	err := ExportAll(s.Open, batches(1))
    	if !errors.Is(err, errReset) || !errors.Is(err, errQuota) {
    		t.Errorf("ExportAll = %v, want an error matching both %q and %q", err, errReset, errQuota)
    	}
    }
hints:
  - "A deferred call runs when its function returns. Which function should that be, if each batch's destination is to be closed when that batch is done?"
  - "Move one batch's work into a function with a named result, `func export(open Opener, b Batch) (err error)`, so a deferred closure can change what it returns."
  - "`defer func() { err = errors.Join(err, w.Close()) }()` keeps whatever the function was returning, adds the close error if there is one, and is nil when both are."
time_limit_ms: 3000
```

```exercise
id: errors-not-panics
title: "Make it idiomatic: a parser that returns errors instead of panicking"
prompt: |
  `ParseRules` reads rate-limit rules from a configuration file. It was
  written the way exceptions are used in Python: the helpers `panic` on bad
  input, and `ParseRules` recovers every panic and turns it into an error.
  Every test passes. But a bad line in a configuration file is an expected
  failure, not a bug, and the blanket `recover` would also turn a genuine
  bug (an index out of range, a nil map) into a misleading "parse rules"
  error.

  Rewrite it the way a Go reviewer expects: each helper returns its result
  and an `error`, `ParseRules` checks them and wraps them with the line
  number using `%w`, and nothing panics or recovers. This exercise forbids
  `panic`, `recover`, `log.Fatal` and `os.Exit` in your file.

  Done when the tests still pass and the checks are quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"strconv"
    	"strings"
    	"time"
    )

    // ErrUnknownUnit is returned, wrapped, for a period other than s, m or h.
    var ErrUnknownUnit = errors.New("unknown unit")

    // Rule limits requests under a path prefix to Limit per Per.
    type Rule struct {
    	Prefix string
    	Limit  int
    	Per    time.Duration
    }

    // ParseRules parses one rule per line, "<prefix> <limit>/<unit>", with unit
    // s, m or h, as in "/api 100/s". Blank lines and lines starting with # are
    // skipped. On a bad line it returns no rules and an error naming the line.
    func ParseRules(text string) (rules []Rule, err error) {
    	defer func() {
    		if r := recover(); r != nil {
    			rules = nil
    			if e, ok := r.(error); ok {
    				err = fmt.Errorf("parse rules: %w", e)
    			} else {
    				err = fmt.Errorf("parse rules: %v", r)
    			}
    		}
    	}()
    	for i, line := range strings.Split(text, "\n") {
    		line = strings.TrimSpace(line)
    		if line == "" || strings.HasPrefix(line, "#") {
    			continue
    		}
    		rules = append(rules, mustParseRule(i+1, line))
    	}
    	return rules, nil
    }

    func mustParseRule(n int, line string) Rule {
    	fields := strings.Fields(line)
    	if len(fields) != 2 {
    		panic(fmt.Sprintf("line %d: want \"<prefix> <limit>/<unit>\", got %q", n, line))
    	}
    	limit, unit, ok := strings.Cut(fields[1], "/")
    	if !ok {
    		panic(fmt.Sprintf("line %d: %q has no /", n, fields[1]))
    	}
    	return Rule{Prefix: fields[0], Limit: mustLimit(n, limit), Per: mustUnit(n, unit)}
    }

    func mustLimit(n int, s string) int {
    	v, err := strconv.Atoi(s)
    	if err != nil {
    		panic(fmt.Errorf("line %d: limit: %w", n, err))
    	}
    	if v < 1 {
    		panic(fmt.Sprintf("line %d: limit %d is below 1", n, v))
    	}
    	return v
    }

    func mustUnit(n int, s string) time.Duration {
    	switch s {
    	case "s":
    		return time.Second
    	case "m":
    		return time.Minute
    	case "h":
    		return time.Hour
    	}
    	panic(fmt.Errorf("line %d: %w %q", n, ErrUnknownUnit, s))
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"strconv"
    	"strings"
    	"testing"
    	"time"
    )

    func TestParsesRulesSkippingCommentsAndBlankLines(t *testing.T) {
    	got, err := ParseRules("# limits\n/api 100/s\n\n/login 5/m\n")
    	if err != nil {
    		t.Fatalf("ParseRules: %v", err)
    	}
    	want := []Rule{{"/api", 100, time.Second}, {"/login", 5, time.Minute}}
    	if len(got) != len(want) {
    		t.Fatalf("ParseRules returned %d rules, want %d: %+v", len(got), len(want), got)
    	}
    	for i := range want {
    		if got[i] != want[i] {
    			t.Errorf("rule %d = %+v, want %+v", i, got[i], want[i])
    		}
    	}
    }

    func TestABadLimitNamesItsLineAndKeepsTheCause(t *testing.T) {
    	rules, err := ParseRules("/api 100/s\n/login five/m\n")
    	if err == nil {
    		t.Fatal("ParseRules accepted a limit of \"five\", want an error")
    	}
    	if !errors.Is(err, strconv.ErrSyntax) {
    		t.Errorf("errors.Is(err, strconv.ErrSyntax) = false for %q, want the parse error kept in the chain", err)
    	}
    	if !strings.Contains(err.Error(), "line 2") {
    		t.Errorf("error %q does not name line 2", err)
    	}
    	if rules != nil {
    		t.Errorf("ParseRules returned %+v alongside an error, want nil", rules)
    	}
    }

    func TestAnUnknownUnitIsErrUnknownUnit(t *testing.T) {
    	_, err := ParseRules("/api 100/d\n")
    	if !errors.Is(err, ErrUnknownUnit) {
    		t.Errorf("ParseRules(\"/api 100/d\") error = %v, want one matching ErrUnknownUnit", err)
    	}
    }

    func TestMalformedLinesAreErrorsNamingTheLine(t *testing.T) {
    	for _, text := range []string{
    		"/api\n",
    		"/api 100\n",
    		"/api 100/s extra\n",
    		"/api 0/s\n",
    	} {
    		rules, err := ParseRules(text)
    		if err == nil || !strings.Contains(err.Error(), "line 1") {
    			t.Errorf("ParseRules(%q) = %+v, %v; want an error naming line 1", text, rules, err)
    		}
    	}
    }

    func TestNoRulesIsNotAnError(t *testing.T) {
    	got, err := ParseRules("# nothing yet\n")
    	if err != nil || len(got) != 0 {
    		t.Errorf("ParseRules(comment only) = %+v, %v; want no rules and no error", got, err)
    	}
    }
forbid:
  - pattern: '\bpanic\('
    message: "A bad line in a configuration file is an expected failure: return an error, and keep panic for bugs."
  - pattern: '\brecover\('
    message: "Nothing in this package should need to recover once the helpers return errors. A recover here would also hide real bugs."
  - pattern: '\blog\.Fatal|\bos\.Exit\b'
    message: "A library must not end the process: return the error and let main decide."
hints:
  - "Give each `must…` helper the signature `(T, error)` and drop the `must` from its name; where it panicked, it returns the zero value and an error."
  - "Add the line number once, in `ParseRules`: `fmt.Errorf(\"parse rules: line %d: %w\", i+1, err)`. The helpers no longer need `n`."
  - "With no recover, `ParseRules` no longer needs named results: return `nil, err` on a bad line, so a failed parse never hands back half the rules."
time_limit_ms: 3000
```

## Senior signals

- You can state the three rules of `defer` (arguments now, calls last-in-first-out at return, named results visible) and derive every `defer` surprise from them, including what Go 1.22's loop change did and did not fix.
- You put cleanup on the line after acquisition with `defer`, and you can say why "defer is slow" stopped being true in Go 1.14 and when a defer is still not open-coded.
- On a write path you treat `Close` as the last write: a named result and `errors.Join`, or an explicit checked `Close`, and `Sync` when durability matters.
- You decide between `panic` and `error` by who fixes the problem, and you allow `Must` only for literals at start-up.
- You know an unrecovered panic in any goroutine ends the process, and that concurrent map writes, stack exhaustion and out-of-memory are fatal errors no `recover` sees.
- You recover only at boundaries, re-panic what you do not own, log the value and the stack, and refuse to recover past shared state that may be half-updated.
- You keep `log.Fatal` and `os.Exit` in `main`, behind a `run` function that returns an error.
- You can map this onto Rust: `Drop` tied to scope against `defer` tied to return, poisoned locks against none, a task's panic caught by Tokio against a goroutine's panic ending the process.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    func f() (n int) {
    	defer func() { n++ }()
    	n = 1
    	defer fmt.Println("deferred:", n)
    	return n * 10
    }

    func main() {
    	fmt.Println(f())
    }
    ```
  options: ["`deferred: 1`, then `11`", "`deferred: 11`, then `11`", "`deferred: 10`, then `11`", "`deferred: 1`, then `10`"]
  answer: 0
  explanation: >-
    The Println's argument is evaluated when its defer statement runs, while n is 1. The return statement sets n to 10; then the deferred calls run in reverse order: Println prints its saved 1, and the closure, which refers to the named result itself, makes it 11 before the caller sees it. Reading n late is what closures do; arguments to a deferred call are fixed early.
- q: |-
    With `go 1.27` in `go.mod`, what does this print?

    ```go
    func main() {
    	for i := range 3 {
    		defer func() { fmt.Print(i) }()
    	}
    	fmt.Print("go ")
    }
    ```
  options: ["`go 333`", "`go 222`", "`go 210`", "`go 012`"]
  answer: 2
  explanation: >-
    Since Go 1.22 each iteration has its own i, so the three closures capture 0, 1 and 2, and deferred calls run last-in-first-out after main's body, giving 210. Before 1.22 (or with go 1.21 in go.mod) the closures shared one variable, whose last value was 2, so it printed 222. Either way the deferred calls wait for main to return, which is why "go" comes first.
- q: |-
    What happens when this program runs?

    ```go
    func start() {
    	defer func() {
    		if p := recover(); p != nil {
    			fmt.Println("recovered:", p)
    		}
    	}()
    	go func() { panic("boom") }()
    	time.Sleep(10 * time.Millisecond)
    }

    func main() {
    	start()
    	fmt.Println("still running")
    }
    ```
  options: ["It crashes with `panic: boom` and exit status 2", "It prints `still running`; the goroutine dies alone", "It prints `recovered: boom`, then `still running`", "It prints `recovered: boom` and then crashes"]
  answer: 0
  explanation: >-
    A panic unwinds only the goroutine it happens in, and recover works only in a deferred call on that goroutine's stack. The anonymous goroutine has no deferred recover, so its panic reaches the top of its own stack and terminates the whole program; start's recover is on another goroutine and never sees it. In Python an exception in a thread ends only that thread, which is the intuition this breaks.
- q: |-
    A reviewer reads this. What do they ask for?

    ```go
    func RunAll(jobs []Job) {
    	for _, j := range jobs {
    		func() {
    			defer func() { recover() }()
    			j.Run()
    		}()
    	}
    	log.Printf("ran %d jobs", len(jobs))
    }
    ```
  options: ["Remove the closure: a defer in a loop is open-coded anyway", "Replace recover with os.Exit, since a panicking job is fatal", "Log the panic value and stack, and report the job as failed", "Move the recover out of the closure, so it covers the whole loop"]
  answer: 2
  explanation: >-
    A recover per job at the loop's boundary is the right place, but this one discards the panic value, so a bug in a job becomes silence and the summary claims every job ran. Recovering is only acceptable when the failure is still reported: log the value with debug.Stack() and count or return the failure. A single recover around the loop would stop at the first panic, and the closure is what makes each job's defer run per iteration.
- q: >-
    A service's main defers a recover that logs and restarts its worker. Which of these failures will that recover see?
  options: ["`panic: assignment to entry in nil map` in main's goroutine", "`fatal error: stack overflow` from runaway recursion", "`fatal error: concurrent map writes` from two goroutines", "`fatal error: out of memory` from a huge allocation"]
  answer: 0
  explanation: >-
    A nil map write in main's own goroutine is an ordinary run-time panic, so main's deferred recover receives it. Concurrent map writes, stack exhaustion and out-of-memory are fatal errors: the runtime prints "fatal error", exits with status 2 and runs no deferred calls, so no recover can intercept them. A recovering boundary is not a substitute for a mutex or a memory limit.
- q: >-
    A shared library function calls log.Fatal when it cannot reach the metrics server. A program that imports it has deferred a bufio.Writer's Flush and a lock file's removal in main. What happens when the library hits the error?
  options: ["Only the deferred calls in the library's own function run", "Both deferred calls run, then the process exits with status 1", "log.Fatal panics, so main's deferred calls run during unwinding", "The process exits with status 1 and neither deferred call runs"]
  answer: 3
  explanation: >-
    log.Fatal is Print followed by os.Exit(1), and os.Exit terminates immediately without running any deferred function, in the library or in main. The buffered output is lost and the lock file stays behind. That is why log.Fatal belongs only in main, behind a run function that returns errors, and why a library returns errors instead.
```
