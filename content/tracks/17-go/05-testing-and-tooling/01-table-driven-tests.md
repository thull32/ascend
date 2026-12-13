---
slug: table-driven-tests
title: "Table-driven tests: cases as data, failures you can read"
description: Why Go tests are a table of named cases, a loop and subtests rather than assertions; failure messages in got-before-want form, t.Helper, t.Cleanup and t.Parallel, comparing with cmp.Diff instead of reflect.DeepEqual, golden files, test layout, coverage, and the assertion-library debate.
minutes: 60
difficulty: medium
tags: [go, golang, testing, table-driven-tests, subtests, go-cmp, golden-files, coverage, testify]
---
A Python service parses HTTP `Range` headers, and its tests are what pytest makes easy: a bare `assert`, a parametrised list, and `pytest.raises` for the error case.

```python
@pytest.mark.parametrize("header,want", [
    ("bytes=0-499", [Range(0, 499)]),
    ("bytes=-200", [Range(800, 999)]),
    ("bytes=500-", [Range(500, 999)]),
])
def test_parse_range(header, want):
    assert parse_range(header, size=1000) == want

def test_rejects_other_units():
    with pytest.raises(MalformedRange):
        parse_range("items=0-1", size=1000)
```

Go's `testing` package gives you none of that: a `*testing.T`, `if` statements, and conventions. So the first month of Go tests rebuilds `assert`:

```go
func assertEqual(t *testing.T, got, want any) {
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("assertion failed: %v != %v", got, want)
	}
}

func TestParseRange(t *testing.T) {
	got, err := ParseRange("bytes=0-499", 1000)
	assertEqual(t, err, nil)
	assertEqual(t, got, []Range{{0, 499}})

	got, err = ParseRange("bytes=-200", 1000)
	assertEqual(t, err, nil)
	assertEqual(t, got, []Range{{800, 999}})

	got, err = ParseRange("bytes=500-", 1000)
	assertEqual(t, err, nil)
	assertEqual(t, got, []Range{{500, 999}})

	_, err = ParseRange("items=0-1", 1000)
	if err == nil || err.Error() != `malformed range: "items=0-1"` {
		t.Fatal("expected an error")
	}
}
```

It compiles, and when the implementation has an off-by-one in suffix ranges (`bytes=-200` ends at byte 1000 of a 1,000-byte resource), it fails like this (Go 1.27.5, the version every block in this lesson was run with):

```text
--- FAIL: TestParseRange (0.00s)
    habit_test.go:66: assertion failed: [{800 1000}] != [{800 999}]
FAIL
```

Line 66 is inside `assertEqual`, the same line for every assertion in the file, so the report does not say which call failed. It does not say what the input was. `Fatalf` stopped the test, so nobody learns whether `bytes=500-` also fails. Which side is expected is a guess. And the last check compares an error's text, so adding context to the message breaks a test whose behaviour has not changed. The review comment is the one Go Code Review Comments, "Useful Test Failures", exists for: a failure should say what was wrong, with what inputs, what was got and what was wanted, because the person debugging it "is not you, and is not your team".

This lesson is about the shape Go tests take instead, and why. Which level to test at is [Testing strategy](/learn/senior-craft/software-craft/testing-strategy)'s subject; this one is the code of a Go test.

## The idiom: cases as data, one loop, subtests

The same test as a Go reviewer expects it:

```go
func TestParseRange(t *testing.T) {
	tests := []struct {
		name    string
		header  string
		size    int64
		want    []Range
		wantErr error
	}{
		{name: "closed", header: "bytes=0-499", size: 1000, want: []Range{{0, 499}}},
		{name: "open ended", header: "bytes=500-", size: 1000, want: []Range{{500, 999}}},
		{name: "suffix", header: "bytes=-200", size: 1000, want: []Range{{800, 999}}},
		{name: "suffix longer than resource", header: "bytes=-5000", size: 1000, want: []Range{{0, 999}}},
		{name: "end clamped", header: "bytes=900-5000", size: 1000, want: []Range{{900, 999}}},
		{name: "two ranges", header: "bytes=0-0, -1", size: 1000, want: []Range{{0, 0}, {999, 999}}},
		{name: "wrong unit", header: "items=0-1", size: 1000, wantErr: ErrMalformed},
		{name: "start after end", header: "bytes=5-1", size: 1000, wantErr: ErrMalformed},
		{name: "past the end", header: "bytes=1000-", size: 1000, wantErr: ErrUnsatisfiable},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			got, err := ParseRange(tc.header, tc.size)
			if !errors.Is(err, tc.wantErr) {
				t.Fatalf("ParseRange(%q, %d) error = %v, want %v", tc.header, tc.size, err, tc.wantErr)
			}
			if diff := cmp.Diff(tc.want, got); diff != "" {
				t.Errorf("ParseRange(%q, %d) mismatch (-want +got):\n%s", tc.header, tc.size, diff)
			}
		})
	}
}
```

Against the same bug:

```text
--- FAIL: TestParseRange (0.00s)
    --- FAIL: TestParseRange/suffix (0.00s)
        table_test.go:90: ParseRange("bytes=-200", 1000) mismatch (-want +got):
              []ranges.Range{
              	{
              		Start: 800,
            - 		End:   999,
            + 		End:   1000,
              	},
              }
    --- FAIL: TestParseRange/suffix_longer_than_resource (0.00s)
        table_test.go:90: ParseRange("bytes=-5000", 1000) mismatch (-want +got):
    (diff trimmed: End 999 wanted, 1000 got)
    --- FAIL: TestParseRange/two_ranges (0.00s)
        table_test.go:90: ParseRange("bytes=0-0, -1", 1000) mismatch (-want +got):
    (diff trimmed: the second range's End, 999 wanted, 1000 got)
FAIL
```

Three cases fail, six pass, and the three failures share a suffix range, which is the diagnosis. The function, its inputs, the differing field and both values are all in the output.

**The table is data.** A slice of an anonymous struct, one row per case, with field names in every literal (Google's best practices, "Use field names in struct literals"), so a zero field is visibly absent. Adding a case is one line, which is what makes people add the edge cases. The Go FAQ, in "Where is my favorite helper function for testing?", makes exactly this argument: when good error messages seem like too much code, make the test table-driven, so the work of a good message is "amortized over many test cases".

**`t.Run` makes each row a subtest.** It runs the function as a new test with its own `*testing.T`, in a new goroutine, and blocks until it finishes. The subtest has its own name (`TestParseRange/suffix`; spaces become underscores), its own pass or fail, and its own `Fatal`: `t.Fatalf` in a row calls `runtime.Goexit` on that row's goroutine, so it ends that row and the loop goes on. Two rows with the same name get `#01` appended, which is why names must be unique. Google's style decisions, "Subtest names", ask for names that read "more like a function identifier than a prose description", and "Identifying the row" forbids using the row's index instead of a name or the inputs.

**The message has a fixed form.** Code Review Comments gives it as `t.Errorf("Foo(%q) = %d; want %d", tt.in, got, tt.want)`: the call with its inputs, then what was got, then what was wanted; the page notes that some frameworks reverse that order and "Go does not". Google's decisions add "Identify the function", "Identify the input", "Got before want", and "Print diffs" for anything bigger than a number, with the direction labelled.

**`cmp.Diff(want, got)` returns the difference as `got - want`**: its documentation says it reports `y - x`, lines prefixed `-` are in `x` only and `+` in `y` only, and it returns an empty string exactly when `cmp.Equal` is true. So the `(-want +got)` label is literal, and the argument order is what makes it true.

**Errors are compared by identity.** `wantErr` holds a sentinel, and `errors.Is(err, tc.wantErr)` matches `ErrMalformed` through the `fmt.Errorf("%w: %q", …)` wrapping. When both are nil it returns true, so success rows need no special case. Google's decisions, "Test error semantics": "don't use string comparison to check what type of error your function returns." [Errors are values](/learn/go/errors-and-types/errors-are-values) covers `errors.Is` and `errors.As`; in a table, `errors.As` becomes a `wantErrType` check, or `cmpopts.EquateErrors()`, which makes `cmp` compare errors with `errors.Is`.

Trace one row, `suffix`, through the loop:

| Step | What runs | Result |
|---|---|---|
| 1 | `t.Run("suffix", f)` starts a goroutine for `f` with a new `*testing.T` named `TestParseRange/suffix` | the parent blocks |
| 2 | `ParseRange("bytes=-200", 1000)` | `[{800 1000}], nil` |
| 3 | `errors.Is(nil, nil)` | true: no `Fatalf` |
| 4 | `cmp.Diff([{800 999}], [{800 1000}])` | a non-empty report |
| 5 | `t.Errorf(…)` | the subtest is marked failed and keeps running to its end |
| 6 | `f` returns; `t.Run` returns `false` to the parent | the loop moves to `suffix longer than resource` |
| 7 | the parent finishes | it is failed because a subtest failed |

## `Errorf` or `Fatalf`

Use `t.Errorf` to report a wrong result and keep going; use `t.Fatalf` when continuing would only produce noise. Google's best practices, "`t.Error` vs. `t.Fatal`", say tests "should generally not abort at the first encountered problem", and the decisions page, "Keep going", reserves `Fatal` for an unexpected condition after which later checks would be meaningless. In the table above, a wrong error is fatal for that row (comparing the values of a call that failed says nothing), and a wrong value is an `Errorf`.

`Fatal` has one hard rule. The `FailNow` documentation says it "must be called from the goroutine running the test or benchmark function, not from other goroutines created during the test", because it works by calling `runtime.Goexit` on the goroutine that calls it. From a goroutine the test started, it marks the test failed and ends that goroutine, not the test: the test function runs on past a failure that was meant to stop it, into checks on state that is no longer valid, or waits forever for a result the ended goroutine was going to send. Google's best practices give it a section, "Don't call `t.Fatal` from separate goroutines". `go vet` checks the common shape:

```go
	for i := range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if _, err := strconv.Atoi(strconv.Itoa(i)); err != nil {
				t.Fatalf("Atoi: %v", err) // wrong goroutine
			}
		}()
	}
```

```text
$ go vet .
fatal_test.go:16:5: call to (*testing.T).Fatalf from a non-test goroutine
```

The check follows `go` statements. With the same body inside `wg.Go(func() { … })`, Go 1.27.5's `go vet` reported nothing, so do not rely on the tool here. `t.Errorf` and `t.Log` are safe from any goroutine; report with them and return, or send the error back to the test goroutine.

## Helpers that point at the caller

A helper that checks something and fails the test should report the caller's line. `t.Helper()` marks the function as a helper; when the testing package prints a file and line, it skips frames belonging to marked functions.

```go
// checkParse is a test helper: t.Helper makes a failure name the caller's line.
func checkParse(t *testing.T, header string, size int64, want []Range) {
	t.Helper()
	got, err := ParseRange(header, size)
	if err != nil {
		t.Fatalf("ParseRange(%q, %d) failed: %v", header, size, err)
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Errorf("ParseRange(%q, %d) mismatch (-want +got):\n%s", header, size, diff)
	}
}

func TestParseRangeShapes(t *testing.T) {
	checkParse(t, "bytes=0-499", 1000, []Range{{0, 499}})
	checkParse(t, "bytes=-200", 1000, []Range{{800, 999}})
	checkParse(t, "bytes=-5000", 1000, []Range{{0, 999}})
}
```

With `t.Helper()`, the two failures name lines 79 and 80, the calls; with the line commented out, both name line 73, the `Errorf` inside the helper (diff bodies cut):

```text
--- FAIL: TestParseRangeShapes (0.00s)
    helper_test.go:79: ParseRange("bytes=-200", 1000) mismatch (-want +got):
    helper_test.go:80: ParseRange("bytes=-5000", 1000) mismatch (-want +got):

--- FAIL: TestParseRangeShapes (0.00s)
    helper_test.go:73: ParseRange("bytes=-200", 1000) mismatch (-want +got):
    helper_test.go:73: ParseRange("bytes=-5000", 1000) mismatch (-want +got):
```

Three conventions surround helpers. A helper that does setup takes `testing.TB`, the interface `*testing.T`, `*testing.B` and `*testing.F` share, so a benchmark or a fuzz target can use it too, and it calls `Fatal` when setup fails (Google's best practices, "Error handling in test helpers"). Fixtures are plain functions returning values, `newTestServer(t)` or `resource(500)`, not a class hierarchy or a global initialised once: each test asks for what it needs and gets its own copy. And the comparison itself belongs in the test function where possible; Google's "Leave testing to the `Test` function" says the ideal place to fail a test is the `Test` function, so a helper that returns a value or an error is better than one that decides pass or fail with a generic message.

```go
// mustAtoi works in tests, benchmarks and fuzz targets alike: it takes
// testing.TB, the interface *testing.T, *testing.B and *testing.F share.
func mustAtoi(tb testing.TB, s string) int64 {
	tb.Helper()
	n, err := strconv.ParseInt(s, 10, 64)
	if err != nil {
		tb.Fatalf("ParseInt(%q): %v", s, err)
	}
	return n
}
```

## Setup and teardown: `t.Cleanup`, and the test's own resources

`defer` runs when the function that registered it returns. `t.Cleanup(f)` runs `f` "when the test (or subtest) and all its subtests complete", in last-added-first-called order. Those are different moments as soon as subtests call `t.Parallel`, because a parallel subtest pauses until its parent's function has returned:

```go
func TestTeardownOrder(t *testing.T) {
	defer fmt.Println("defer: TestTeardownOrder's function returned")
	t.Cleanup(func() { fmt.Println("cleanup: the test and all its subtests finished") })
	for _, name := range []string{"first", "second"} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			fmt.Println("subtest", name, "running")
		})
	}
	fmt.Println("loop done")
}
```

```text
=== RUN   TestTeardownOrder
=== RUN   TestTeardownOrder/first
=== PAUSE TestTeardownOrder/first
=== RUN   TestTeardownOrder/second
=== PAUSE TestTeardownOrder/second
loop done
defer: TestTeardownOrder's function returned
=== CONT  TestTeardownOrder/first
subtest first running
=== CONT  TestTeardownOrder/second
subtest second running
cleanup: the test and all its subtests finished
--- PASS: TestTeardownOrder (0.00s)
```

The deferred call ran before either subtest did. A `defer db.Close()` in that position closes the database before the queries run. Cleanup also works from a helper: a `newTestDB(t)` that registers its own `t.Cleanup(db.Close)` cannot be forgotten by its callers, which `defer` cannot offer because it belongs to the helper's frame.

The `testing` package now owns most of what tests used to set up by hand:

- `t.TempDir()` (Go 1.15) returns a fresh directory, removed by a cleanup. Every call gets a new one, so parallel tests never share files.
- `t.Setenv(k, v)` (Go 1.17) sets a variable and restores it afterwards. The environment belongs to the whole process, so it panics in a parallel test.
- `t.Context()` (Go 1.24) returns a context that is cancelled just before the cleanups run, so a background goroutine started by the test is told to stop and its cleanup can wait for it. Use it instead of `context.Background()` in tests.
- `t.Chdir` (Go 1.24) and `t.ArtifactDir()` (Go 1.26, a directory kept when you pass `-artifacts`) round out the set.

The exercise sandbox for this track has no file system and no environment, so `TempDir` and `Setenv` belong to tests on your own machine.

## `t.Parallel`, shared state and the loop variable

`t.Parallel()` pauses the test and resumes it alongside the other parallel tests: top-level tests after all serial tests have finished, subtests after their parent's function has returned. Two things follow. Everything a parallel subtest touches must be safe to share, because rows now run at the same time against the same fixtures; and the subtest's closure runs after the loop has finished.

The second point was a real bug until Go 1.22. Before it, a `for` loop had one variable for the whole loop, so every closure saw its final value. The Go blog post "Fixing For Loops in Go 1.22" (David Chase and Russ Cox, 2023) uses exactly this shape: a parallel table test that passes because every subtest checks the last element. The loop below, in a file built with Go 1.21 semantics (`//go:build go1.21` sets a file's language version):

```go
	for _, v := range []int{1, 2, 4, 6} {
		t.Run("", func(t *testing.T) {
			t.Parallel()
			if v%2 != 0 {
				t.Errorf("%d is odd", v)
			}
			t.Log("checked", v)
		})
	}
```

```text
=== CONT  TestEven/#00
    loopvar_test.go:14: checked 6
=== CONT  TestEven/#03
    loopvar_test.go:14: checked 6
=== CONT  TestEven/#01
    loopvar_test.go:14: checked 6
=== CONT  TestEven/#02
    loopvar_test.go:14: checked 6
--- PASS: TestEven (0.00s)
```

Four subtests, all checking 6, and a pass. With Go 1.22 semantics each iteration has its own `v`, the same file reports `1 is odd`, and the test fails as it should. The semantics follow the `go` line of the module's `go.mod`, not the compiler you run, so a module still declaring `go 1.21` has the old behaviour on a new toolchain. In code written for 1.22 and later, the old workaround `tc := tc` is noise and can go. Note also the names `#00` to `#03`: an empty subtest name is legal and useless, since `-run` cannot select it.

What 1.22 did not fix is shared state. Rows that write to one map, append to one slice or mutate one fixture race when they are parallel; `go test -race` finds that (the race detector is covered in [Sharing memory safely](/learn/go/concurrency/sharing-memory-safely)), and the fix is a fixture per row. Mark rows parallel when each is slow and independent, not by reflex: a parser's rows run in microseconds.

## Comparing values: `==`, `cmp.Diff`, and why not `reflect.DeepEqual`

Use `==` when the type is comparable: numbers, strings, and structs of those. A struct holding a slice or a map is not comparable, and `==` does not compile. The habit's answer is `reflect.DeepEqual`, and three things are wrong with it, shown by one program:

```go
	var none []Range   // what the test wants: nil
	empty := []Range{} // what the code returned
	fmt.Println(reflect.DeepEqual(none, empty))
	fmt.Printf("%v %v\n", none, empty)
	fmt.Print(cmp.Diff(none, empty))
	fmt.Println(cmp.Equal(none, empty, cmpopts.EquateEmpty()))
```

```text
false
[] []
  []main.Range(
- 	nil,
+ 	{},
  )
true
```

First, `DeepEqual` says a nil slice and an empty slice differ, which is rarely what the test means. Second, the obvious failure message then prints `[] != []`. `cmp.Diff` makes the same distinction but shows it (`nil` against `{}`), and `cmpopts.EquateEmpty()` says on the page that empty is empty. Third, `DeepEqual` compares unexported fields silently, so a test starts failing because of a cache field it never meant to check. `cmp` refuses instead:

```go
	want := Invoice{ID: "inv-1", Lines: []string{"a", "b"}}
	got := Invoice{ID: "inv-1", Lines: []string{"b", "a"}, Created: time.Now()}
	fmt.Println(cmp.Equal(want, got,
		cmpopts.IgnoreFields(Invoice{}, "Created"),
		cmpopts.SortSlices(func(a, b string) bool { return a < b }),
		cmpopts.IgnoreUnexported(Invoice{}),
	))
```

```text
true
panic: cannot handle unexported field at {main.Invoice}.cache:
	"main".Invoice
consider using a custom Comparer; if you control the implementation of type, you can also consider using an Exporter, AllowUnexported, or cmpopts.IgnoreUnexported
```

With the options, the comparison says what the test cares about: ignore the timestamp, treat the lines as a set, skip private state. Without them it panics and names the field. These four options cover most tests: `IgnoreFields` for generated IDs and timestamps, `EquateEmpty` for nil against empty, `SortSlices` for results whose order is not part of the contract, `IgnoreUnexported` (or `AllowUnexported` when private state is the point). `EquateApproxTime` and `EquateApprox` handle clocks and floats.

Google's style decisions, "Equality comparison and diffs", put it bluntly: "`reflect.DeepEqual` should not be used for checking equality"; use `cmp.Equal` and `cmp.Diff`, from a package that "is not part of the Go standard library, it is maintained by the Go team". Two cautions from `cmp`'s own documentation: it is meant for tests only, because it "may panic if it cannot compare the values", and the `Diff` format is not stable, so never parse it or compare it with a stored string. "Compare stable results" in the decisions is the general form: do not assert on output that a package you do not own may change, such as `json.Marshal`'s spacing or an error's wording.

## Golden files

When the output is large and textual (a rendered template, generated code, a CLI's help text, a multi-part HTTP response), a literal in the table becomes unreadable. A golden file keeps the expected output in `testdata/`, a directory the `go` tool ignores when it builds packages, and a flag rewrites it:

```go
var update = flag.Bool("update", false, "rewrite the golden files in testdata/")

func TestContentRanges(t *testing.T) {
	rs, err := ParseRange("bytes=0-99,200-299,-50", 1000)
	if err != nil {
		t.Fatal(err)
	}
	got := ContentRanges(rs, 1000)

	golden := filepath.Join("testdata", t.Name()+".golden")
	if *update {
		if err := os.WriteFile(golden, []byte(got), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(golden)
	if err != nil {
		t.Fatalf("%v (run go test -update to create it)", err)
	}
	if diff := cmp.Diff(string(want), got); diff != "" {
		t.Errorf("ContentRanges mismatch (-want +got):\n%s", diff)
	}
}
```

```text
$ go test .
--- FAIL: TestContentRanges (0.00s)
    golden_test.go:94: open testdata/TestContentRanges.golden: no such file or directory (run go test -update to create it)
$ go test -update .
ok  	ranges	0.003s
$ cat testdata/TestContentRanges.golden
Content-Range: bytes 0-99/1000
Content-Range: bytes 200-299/1000
Content-Range: bytes 950-999/1000
```

The flag is package-local: `go test ./... -update` fails in every package that does not define it, with `flag provided but not defined: -update`, so run it per package. Golden files are the right tool when the output is the product and a human can judge a diff of it. They rot in one way: `-update` turns "the test failed" into "the expected output changed" without anyone deciding the new output is right, so a golden diff in a pull request has to be read like code. They also need deterministic output: map iteration order, timestamps and absolute paths make a golden file flap.

## Where tests live

A file ending in `_test.go` is compiled only by `go test`. It can declare `package ranges`, the package under test, and see everything unexported (white-box), or `package ranges_test`, an external package in the same directory that imports `ranges` like any user would and sees only the exported API (black-box). Google's style decisions, "Test package", describe both. Prefer `_test` packages for tests of the public contract, since they cannot depend on internals and they double as usage examples. When a black-box test needs one internal hook, the standard library's own trick is a file named `export_test.go` in `package ranges` that re-exports it, compiled only during tests:

```go
// export_test.go is compiled only with the package's tests, so black-box
// tests in package ranges_test can reach an unexported function through it.
var ParseSpec = parseSpec
```

`TestMain(m *testing.M)` replaces the generated main for the package's tests: it runs once, in the main goroutine, around `m.Run()`. Use it for setup that genuinely is per process, such as starting a shared database container. Google's best practices, "When to use a custom `TestMain` entrypoint", say it "should not be your first choice"; a fixture function with `t.Cleanup` keeps setup next to the test that needs it, and `sync.Once` inside a fixture amortises an expensive load without a `TestMain`. If you write one, it may simply return after `m.Run()`, and the wrapper exits with its result, so deferred cleanups run:

```go
func TestMain(m *testing.M) {
	dir, err := os.MkdirTemp("", "ranges-corpus")
	if err != nil {
		log.Fatal(err)
	}
	defer os.RemoveAll(dir) // runs: TestMain returns, then the wrapper exits
	corpusDir = dir
	m.Run()
}
```

Examples are tests too. A function named `ExampleParseRange` in a test file is compiled, shown in the package's documentation under `ParseRange`, and, when it ends with an `// Output:` comment, run and compared with what it printed:

```go
func ExampleParseRange() {
	rs, err := ParseRange("bytes=0-499,-100", 1000)
	fmt.Println(rs, err)
	// Output: [{0 499} {900 999}] <nil>
}
```

Against the off-by-one build it fails with `got:` and `want:` sections, and the documentation can no longer drift away from the code. Go Code Review Comments, "Examples", asks for examples of intended usage whenever you add a new package. Keep examples for usage; edge cases belong in the table.

## Running them: selection, repetition, order

`-run` takes a regular expression per level, split on `/`, and each element is unanchored:

```text
$ go test -run 'TestParseRange/suffix' -v .
=== RUN   TestParseRange
=== RUN   TestParseRange/suffix
=== RUN   TestParseRange/suffix_longer_than_resource
```

`-run 'TestParseRange/^suffix$'` selects one row; spaces in the pattern are matched as underscores, so `-run 'TestParseRange/open ended'` works. Examples match `-run` too: `-run 'ParseRange/^suffix$'` also ran `ExampleParseRange`, because examples have no subtests and their name matched the first element.

Four more flags:

- **The cache.** `go test` caches a passing package result and prints `(cached)` the next time if nothing it depends on changed. `-count=1` forces a real run; `-count=50` runs every test fifty times, the first tool for a suspected flake.
- **`-shuffle=on`** randomises the order in which tests and benchmarks run and prints the seed (`-test.shuffle 1797154037283018460`); `-shuffle=<seed>` replays it. A test that passes only after another one ran depends on shared state.
- **`-failfast`** stops starting new tests after the first failure, subtests included: in the table above it ran `closed` and `open_ended`, failed `suffix`, and stopped.
- **`-v`** prints `=== RUN` as each test starts, `=== PAUSE` and `=== CONT` around parallel tests, and the `--- PASS`/`--- FAIL` tree at the end. A log line belongs to the test named by the nearest `===` line above it.

## Coverage, and what it does not tell you

`go test -cover` instruments the package's statements and reports the share executed. `-coverprofile=c.out` writes per-block counts, and `go tool cover -func=c.out` (or `-html=c.out`) turns them into something to read:

```text
$ go test -coverprofile=c.out .
ok  	ranges	0.004s	coverage: 90.3% of statements
$ go tool cover -func=c.out
ranges/ranges.go:22:	ParseRange	88.9%
ranges/ranges.go:63:	ContentRanges	100.0%
total:			(statements)	90.3%
```

The profile's zero-count lines (`ranges/ranges.go:31.4,32.1 1 0`: from line 31, column 4, to line 32, column 1, one statement, run zero times) point at the three malformed-input branches the table never reaches: a spec without a dash, a non-numeric suffix, a non-numeric start. That is what coverage is good for: a map of what no test executes.

It is not a measure of what is tested. This test, run against the build with the off-by-one, also reports 88.9% for `ParseRange`:

```go
func TestParseRangeRuns(t *testing.T) {
	for _, h := range []string{"bytes=0-499", "bytes=500-", "bytes=-200", "bytes=900-5000",
		"bytes=0-0, -1", "items=0-1", "bytes=5-1", "bytes=1000-"} {
		ParseRange(h, 1000) // asserts nothing
	}
}
```

Coverage counts statements executed, not results checked, and a team that gates merges on a percentage gets tests like this one. Judge a test by whether it fails when the code is wrong, which is what the first exercise makes you prove.

## Time and concurrency: `testing/synctest`

Code with timeouts, retries and goroutines used to be tested with real sleeps, which made it slow and flaky. Since Go 1.25, `testing/synctest` runs a test in a bubble with a fake clock: time advances only when every goroutine in the bubble is durably blocked, so an hour-long timeout fires instantly and deterministically, and `synctest.Wait` lets the test observe a settled state. [Goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) and the rest of the concurrency module use it in every exercise, and [Testing with dependencies](/learn/go/testing-and-tooling/testing-with-dependencies) uses it for clocks and retries.

## What the community settled on, and where it still argues

On the shape there is no argument: a table of named cases, subtests, messages in got-before-want form, `cmp` for structures, `errors.Is` for errors. The argument is about assertion libraries.

The Go team's position is in the FAQ. Under "Why does Go not have assertions?", assertions are "undeniably convenient, but our experience has been that programmers use them as a crutch to avoid thinking about proper error handling and reporting", and "Where is my favorite helper function for testing?" applies that to tests: proper error handling means letting other tests run after one has failed, and testing frameworks "tend to develop into mini-languages of their own", while "We'd rather write tests in Go; it's one fewer language to learn". Google's style decisions, "Assertion libraries", say "Do not create “assertion libraries” as helpers for testing", because they "tend to either stop the test early or omit relevant information about what the test got right", and because many of them fragment the developer experience; "Use package `testing`" records that it is the only testing framework permitted for Go in Google's codebase.

The ecosystem voted the other way. On pkg.go.dev, when this lesson was written, `github.com/stretchr/testify/require` was listed as imported by 11,945 modules and `testify/assert` by 11,085, against 5,007 for `go-cmp/cmp`. What testify gets right:

- **Less ceremony.** `require.NoError(t, err)` is one line where the standard form is three.
- **A uniform failure format**, including a diff for unequal values.
- **The `assert`/`require` split encodes `Errorf`/`Fatalf`.** `require` "implements the same assertions as the assert package but stops test execution when a test fails".

And where it costs:

- **The order is reversed.** `assert.Equal(t, expected, actual)` takes want before got, the opposite of Go's convention; swapped arguments produce messages that call the wrong value "expected", and nothing checks the order.
- **The input is missing unless you add it.** The message says the values differ, not which call with which arguments produced them; the message arguments that fix this are optional, so in practice they are left out.
- **A second vocabulary.** `Equal`, `EqualValues`, `Exactly`, `ElementsMatch`, `Subset`, `Empty` (whose definition of "empty" differs for arrays, slices and pointers): each reader has to know what each one means, which is the FAQ's "mini-language".

This course's position: in code you start, use the standard library and `go-cmp`, tables and subtests, and messages in the canonical form; the boilerplate disappears into the table, and every failure carries its input. Never write a home-grown assertion library: it combines the costs of both sides. In a codebase that already uses testify, follow it consistently, use `require` for preconditions and `assert` for checks, use `ErrorIs` rather than error strings, and still put the input in the message. Flag a test that cannot be debugged from its output, whichever library produced it.

## When to break the rule

- **One or two cases.** A table with one row is ceremony; write the test straight.
- **Cases with different logic.** Google's decisions, "Data-driven test cases", warn about rows whose values dictate conditional behaviour inside the test: a table with `if tc.checkHeaders { … }` branches is harder to read than separate test functions, and the duplication is the price of clarity. A table is for many inputs through the same steps.
- **Small expected output inline, large output golden.** A golden file for three lines hides the expectation in another file; an inline literal of three hundred lines hides the test.
- **Subtests are optional.** "Subtests can be useful (particularly for table-driven tests), but using them is not mandatory", say Google's decisions. A loop that prints the inputs in every message without `t.Run` is acceptable; you lose selection with `-run` and per-row `Fatal`.

## How it fails in production

**A parallel suite fails only in CI, or only sometimes.** Symptom: rows pass alone (`-run` on one) and fail together, or fail with `-shuffle` or `-count=20`. Diagnosis: rows share a fixture (one map, one temporary directory, one database row) and mutate it; `go test -race` usually names the two writers, and a `defer` teardown in the parent ran before the parallel rows did. Fix: a fixture per row, `t.Cleanup` instead of `defer`, `t.TempDir` and unique keys instead of shared names.

**A bug becomes the expected output.** Symptom: production behaviour changed and every test is green. Diagnosis: `git log testdata/` shows the golden files regenerated with `-update` in the same commit as the change. Fix: review golden diffs as code, keep golden files small enough to read, and keep the update flag out of CI.

**Every test of a type panics after a harmless change.** Symptom: someone adds an unexported field (a mutex, a cache) and dozens of tests fail with `cannot handle unexported field`. Diagnosis: tests compare the whole struct with `cmp`, which refuses to read private state. Fix: decide what the contract is (`IgnoreUnexported`, or compare an exported view of the value), and put the option in one shared variable rather than in every call.

**A test keeps passing on the wrong error.** Symptom: a refactor returns `ErrUnsatisfiable` where `ErrMalformed` was meant, and nothing fails; or a reworded message breaks forty tests that still behave correctly. Diagnosis: tests compare `err.Error()` with strings, or only check `err != nil`. Fix: sentinel or typed errors and `errors.Is`/`errors.As` in the table, as [Errors are values](/learn/go/errors-and-types/errors-are-values) designs them.

## What a reviewer flags

- **`if !reflect.DeepEqual(got, want)`.** Fix: `cmp.Diff(want, got)` with the options the contract needs, printed with `(-want +got)`.
- **A failure message without the input or without want.** Fix: `Func(%q) = %v, want %v`, got first.
- **Copy-pasted blocks that differ in one literal.** Fix: a table with named rows and one `t.Run` loop.
- **A helper that fails tests without `t.Helper()`.** Fix: add it, and take `testing.TB` if benchmarks could use it.
- **`t.Fatal` inside a goroutine.** Fix: `t.Errorf` and return, or send the error back to the test goroutine.
- **`defer` teardown in a test with parallel subtests.** Fix: `t.Cleanup`.
- **`err.Error() == "…"` or `strings.Contains(err.Error(), …)`.** Fix: `errors.Is` or `errors.As`.
- **Subtest names that are indexes, empty, or duplicated.** Fix: a name per row that `-run` can select.
- **A home-grown `assert` package.** Fix: delete it in favour of the standard form, or the library the codebase already uses.
- **Golden files regenerated without a reviewable diff.** Fix: ask for the diff, or split the regeneration into its own commit.

## Exercises

Tests are code you write, so these two exercises turn the usual direction around. In the first, your file is the table: the grader runs your cases against a correct implementation and against broken ones, and your table must catch every bug without failing the correct code. In the second, your file is the test, written against a small interface so that the grader can run it with a fake `T` and read what it reports.

```exercise
id: version-compare-cases
title: "Fix it: a test table that lets six bugs through"
prompt: |
  A release tool orders versions with `Compare(a, b string) int`, which
  returns -1 when `a` sorts before `b`, 0 when they are equal and 1 when
  `a` sorts after `b`. Versions are `MAJOR.MINOR.PATCH`, optionally
  followed by `-PRERELEASE` and then `+BUILD`, and the rules are:

  - MAJOR, MINOR and PATCH are compared as numbers, in that order.
  - When those are equal, a version with a prerelease sorts before the
    same version without one (`1.0.0-rc.1` before `1.0.0`).
  - Two prereleases are compared identifier by identifier (split on
    `.`): two numbers numerically, two words as text, a number before a
    word, and a shorter list first when it is a prefix of the other.
  - `+BUILD` metadata is ignored: `1.0.0+a` and `1.0.0+b` are equal.

  Your file is the test table: `Cases()` returns the rows. The grader runs
  them against a correct `Compare` and against six broken ones (their
  bugs are named in the test names). Today two rows catch none of them.

  Add rows until every broken `Compare` fails at least one row, while the
  correct one passes them all. Keep each name unique and non-empty, as a
  subtest name must be. Every input is a valid version.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    // Case is one row of the table for Compare(A, B). Want is -1 when A sorts
    // before B, 0 when they are equal, and 1 when A sorts after B.
    type Case struct {
    	Name string
    	A, B string
    	Want int
    }

    // Cases is the test table for Compare.
    func Cases() []Case {
    	return []Case{
    		{Name: "equal", A: "1.2.3", B: "1.2.3", Want: 0},
    		{Name: "newer major", A: "2.0.0", B: "1.9.9", Want: 1},
    	}
    }
test_file:
  go: |
    package exercise

    import (
    	"cmp"
    	"slices"
    	"strconv"
    	"strings"
    	"testing"
    )

    // The grader runs your table against a correct Compare and against broken
    // ones. Each broken one must fail at least one of your cases; the correct one
    // must pass them all.

    type version struct {
    	core  [3]string
    	pre   string // "" when there is no prerelease
    	build string
    }

    func split(s string) version {
    	var v version
    	s, v.build, _ = strings.Cut(s, "+")
    	s, v.pre, _ = strings.Cut(s, "-")
    	copy(v.core[:], strings.SplitN(s, ".", 3))
    	return v
    }

    func num(s string) int {
    	n, _ := strconv.Atoi(s)
    	return n
    }

    func compareCore(a, b version) int {
    	for i := range a.core {
    		if c := cmp.Compare(num(a.core[i]), num(b.core[i])); c != 0 {
    			return c
    		}
    	}
    	return 0
    }

    // comparePre orders two prereleases: no prerelease sorts after any
    // prerelease, and identifiers compare one by one, numerically when both are
    // numbers, a number before a word, and a shorter list first when one is a
    // prefix of the other.
    func comparePre(a, b string) int {
    	switch {
    	case a == b:
    		return 0
    	case a == "":
    		return 1
    	case b == "":
    		return -1
    	}
    	return slices.CompareFunc(strings.Split(a, "."), strings.Split(b, "."), func(x, y string) int {
    		nx, errx := strconv.Atoi(x)
    		ny, erry := strconv.Atoi(y)
    		switch {
    		case errx == nil && erry == nil:
    			return cmp.Compare(nx, ny)
    		case errx == nil:
    			return -1
    		case erry == nil:
    			return 1
    		}
    		return strings.Compare(x, y)
    	})
    }

    func correct(a, b string) int {
    	va, vb := split(a), split(b)
    	if c := compareCore(va, vb); c != 0 {
    		return c
    	}
    	return comparePre(va.pre, vb.pre)
    }

    // failingCase returns the first case that compare gets wrong, if any.
    func failingCase(compare func(a, b string) int) (Case, bool) {
    	for _, c := range Cases() {
    		if compare(c.A, c.B) != c.Want {
    			return c, true
    		}
    	}
    	return Case{}, false
    }

    func requireCaught(t *testing.T, bug string, compare func(a, b string) int) {
    	t.Helper()
    	if _, caught := failingCase(compare); !caught {
    		t.Errorf("all %d cases pass against a Compare that %s, so that bug would ship; add a case it gets wrong", len(Cases()), bug)
    	}
    }

    func TestEveryCasePassesTheCorrectCompare(t *testing.T) {
    	for _, c := range Cases() {
    		t.Run(c.Name, func(t *testing.T) {
    			if got := correct(c.A, c.B); got != c.Want {
    				t.Errorf("Compare(%q, %q) = %d, want %d: this case expects the wrong answer", c.A, c.B, got, c.Want)
    			}
    		})
    	}
    }

    func TestCaseNamesAreUniqueAndNonEmpty(t *testing.T) {
    	seen := map[string]bool{}
    	for i, c := range Cases() {
    		if strings.TrimSpace(c.Name) == "" {
    			t.Errorf("case %d (Compare(%q, %q)) has no name; go test -run needs one to select it", i, c.A, c.B)
    		}
    		if seen[c.Name] {
    			t.Errorf("two cases are named %q; go test would report the second as %q", c.Name, c.Name+"#01")
    		}
    		seen[c.Name] = true
    	}
    }

    func TestCatchesNumbersComparedAsText(t *testing.T) {
    	requireCaught(t, "compares MAJOR, MINOR and PATCH as text instead of numbers", func(a, b string) int {
    		va, vb := split(a), split(b)
    		if c := slices.Compare(va.core[:], vb.core[:]); c != 0 {
    			return c
    		}
    		return comparePre(va.pre, vb.pre)
    	})
    }

    func TestCatchesAnIgnoredPatch(t *testing.T) {
    	requireCaught(t, "never looks at PATCH", func(a, b string) int {
    		va, vb := split(a), split(b)
    		va.core[2], vb.core[2] = "0", "0"
    		if c := compareCore(va, vb); c != 0 {
    			return c
    		}
    		return comparePre(va.pre, vb.pre)
    	})
    }

    func TestCatchesAOneSidedComparison(t *testing.T) {
    	requireCaught(t, "returns 0 whenever A is older than B", func(a, b string) int {
    		return max(correct(a, b), 0)
    	})
    }

    func TestCatchesAPrereleaseSortedAfterItsRelease(t *testing.T) {
    	requireCaught(t, "sorts a prerelease after its release", func(a, b string) int {
    		va, vb := split(a), split(b)
    		if c := compareCore(va, vb); c != 0 {
    			return c
    		}
    		return strings.Compare(va.pre, vb.pre)
    	})
    }

    func TestCatchesPrereleaseNumbersComparedAsText(t *testing.T) {
    	requireCaught(t, "compares numeric prerelease identifiers as text", func(a, b string) int {
    		va, vb := split(a), split(b)
    		if c := compareCore(va, vb); c != 0 {
    			return c
    		}
    		if va.pre == "" || vb.pre == "" {
    			return comparePre(va.pre, vb.pre)
    		}
    		return strings.Compare(va.pre, vb.pre)
    	})
    }

    func TestCatchesBuildMetadataThatChangesTheOrder(t *testing.T) {
    	requireCaught(t, "orders versions by their +BUILD metadata", func(a, b string) int {
    		if c := correct(a, b); c != 0 {
    			return c
    		}
    		return strings.Compare(split(a).build, split(b).build)
    	})
    }
hints:
  - "Each broken Compare is wrong only on some inputs. For each one, ask which pair of versions makes it give a different answer from the rules, and write that pair down as a row."
  - "Two of the bugs only show on two-digit numbers: `9` sorts after `10` as text."
  - "A comparison has two directions. A table whose every row expects 0 or 1 cannot tell a correct Compare from one that never returns -1."
```

```exercise
id: parse-version-table
title: "Make it idiomatic: twelve hand-written subtests become a table"
prompt: |
  `CheckParseVersion` is the test for a semantic-version parser. In a real
  test file it would be `func TestParseVersion(t *testing.T)`; here it takes
  a small interface `T` (the `Run`, `Errorf` and `Helper` of `*testing.T`)
  and the parser as a function, so the grader can run it against a correct
  parser and against broken ones and read which subtests ran and what they
  reported. It works: every test passes.

  It is also twelve copies of the same block, each with its input typed
  twice and compared with `reflect.DeepEqual`, and its failure messages
  never say what was wanted. Rewrite it the way a Go reviewer expects:
  one table of named cases (input, wanted `Version`, whether an error is
  wanted), one loop calling `t.Run` with the case's name, `cmp.Diff`
  (from `github.com/google/go-cmp/cmp`) for the value with a message in
  the form `ParseVersion(%q) mismatch (-want +got):\n%s`, and an error
  check that reports the input and what was wanted.

  Keep the twelve cases. The tests check that a correct parser passes,
  that each case runs as its own named subtest calling the parser once,
  that three broken parsers each fail a subtest, and that every failure
  message quotes the input it parsed.

  Done when the tests still pass and the checks are quiet: this exercise
  forbids `reflect` and more than one call to `Run` in your file.
languages: [go]
starter:
  go: |
    package exercise

    import "reflect"

    // Version is a parsed semantic version.
    type Version struct {
    	Major, Minor, Patch int
    	Pre                 []string // prerelease identifiers; nil when there are none
    }

    // T is the part of *testing.T that CheckParseVersion uses. In a real test
    // file this would be func TestParseVersion(t *testing.T); taking T lets the
    // grader run it against broken parsers and read what it reports.
    type T interface {
    	Run(name string, f func(t T)) bool
    	Errorf(format string, args ...any)
    	Helper()
    }

    // CheckParseVersion tests a ParseVersion implementation.
    func CheckParseVersion(t T, parse func(string) (Version, error)) {
    	t.Run("plain", func(t T) {
    		got, err := parse("1.2.3")
    		if err != nil || !reflect.DeepEqual(got, Version{Major: 1, Minor: 2, Patch: 3}) {
    			t.Errorf("ParseVersion(%q) = %v, %v", "1.2.3", got, err)
    		}
    	})
    	t.Run("zeros", func(t T) {
    		got, err := parse("0.0.0")
    		if err != nil || !reflect.DeepEqual(got, Version{}) {
    			t.Errorf("ParseVersion(%q) = %v, %v", "0.0.0", got, err)
    		}
    	})
    	t.Run("two digits", func(t T) {
    		got, err := parse("10.20.30")
    		if err != nil || !reflect.DeepEqual(got, Version{Major: 10, Minor: 20, Patch: 30}) {
    			t.Errorf("ParseVersion(%q) = %v, %v", "10.20.30", got, err)
    		}
    	})
    	t.Run("prerelease", func(t T) {
    		got, err := parse("1.2.3-alpha")
    		if err != nil || !reflect.DeepEqual(got, Version{Major: 1, Minor: 2, Patch: 3, Pre: []string{"alpha"}}) {
    			t.Errorf("ParseVersion(%q) = %v, %v", "1.2.3-alpha", got, err)
    		}
    	})
    	t.Run("dotted prerelease", func(t T) {
    		got, err := parse("1.0.0-rc.1")
    		if err != nil || !reflect.DeepEqual(got, Version{Major: 1, Pre: []string{"rc", "1"}}) {
    			t.Errorf("ParseVersion(%q) = %v, %v", "1.0.0-rc.1", got, err)
    		}
    	})
    	t.Run("empty", func(t T) {
    		if _, err := parse(""); err == nil {
    			t.Errorf("ParseVersion(%q) succeeded", "")
    		}
    	})
    	t.Run("two parts", func(t T) {
    		if _, err := parse("1.2"); err == nil {
    			t.Errorf("ParseVersion(%q) succeeded", "1.2")
    		}
    	})
    	t.Run("four parts", func(t T) {
    		if _, err := parse("1.2.3.4"); err == nil {
    			t.Errorf("ParseVersion(%q) succeeded", "1.2.3.4")
    		}
    	})
    	t.Run("leading v", func(t T) {
    		if _, err := parse("v1.2.3"); err == nil {
    			t.Errorf("ParseVersion(%q) succeeded", "v1.2.3")
    		}
    	})
    	t.Run("leading zero", func(t T) {
    		if _, err := parse("01.2.3"); err == nil {
    			t.Errorf("ParseVersion(%q) succeeded", "01.2.3")
    		}
    	})
    	t.Run("not a number", func(t T) {
    		if _, err := parse("1.x.3"); err == nil {
    			t.Errorf("ParseVersion(%q) succeeded", "1.x.3")
    		}
    	})
    	t.Run("empty prerelease", func(t T) {
    		if _, err := parse("1.2.3-"); err == nil {
    			t.Errorf("ParseVersion(%q) succeeded", "1.2.3-")
    		}
    	})
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"strconv"
    	"strings"
    	"testing"
    )

    // fakeT records what CheckParseVersion does with it: the subtests it runs,
    // the failures each reports, and the inputs each passes to the parser.
    type fakeT struct {
    	name     string
    	subtests []*fakeT
    	failures []string
    	inputs   []string
    }

    // running is the fakeT whose function is executing; the parser wrapper
    // records its inputs there.
    var running *fakeT

    func (f *fakeT) Run(name string, fn func(t T)) bool {
    	sub := &fakeT{name: name}
    	f.subtests = append(f.subtests, sub)
    	parent := running
    	running = sub
    	fn(sub)
    	running = parent
    	return len(sub.failures) == 0
    }

    func (f *fakeT) Errorf(format string, args ...any) {
    	f.failures = append(f.failures, fmt.Sprintf(format, args...))
    }

    func (f *fakeT) Helper() {}

    // check runs CheckParseVersion against parse and returns the root fakeT.
    func check(parse func(string) (Version, error)) *fakeT {
    	root := &fakeT{name: "TestParseVersion"}
    	running = root
    	CheckParseVersion(root, func(s string) (Version, error) {
    		running.inputs = append(running.inputs, s)
    		return parse(s)
    	})
    	running = nil
    	return root
    }

    func correct(s string) (Version, error) {
    	core, pre, hasPre := strings.Cut(s, "-")
    	parts := strings.Split(core, ".")
    	if len(parts) != 3 {
    		return Version{}, fmt.Errorf("version %q: want MAJOR.MINOR.PATCH", s)
    	}
    	var n [3]int
    	for i, p := range parts {
    		v, err := strconv.Atoi(p)
    		if err != nil || v < 0 || p[0] == '+' || (len(p) > 1 && p[0] == '0') {
    			return Version{}, fmt.Errorf("version %q: bad number %q", s, p)
    		}
    		n[i] = v
    	}
    	v := Version{Major: n[0], Minor: n[1], Patch: n[2]}
    	if hasPre {
    		if pre == "" {
    			return Version{}, errors.New("empty prerelease")
    		}
    		v.Pre = strings.Split(pre, ".")
    	}
    	return v, nil
    }

    func dropsPrerelease(s string) (Version, error) {
    	v, err := correct(s)
    	v.Pre = nil
    	return v, err
    }

    func acceptsLeadingV(s string) (Version, error) {
    	return correct(strings.TrimPrefix(s, "v"))
    }

    func swapsMinorAndPatch(s string) (Version, error) {
    	v, err := correct(s)
    	v.Minor, v.Patch = v.Patch, v.Minor
    	return v, err
    }

    // failed returns the subtests that reported a failure.
    func failed(root *fakeT) []*fakeT {
    	var out []*fakeT
    	for _, s := range root.subtests {
    		if len(s.failures) > 0 {
    			out = append(out, s)
    		}
    	}
    	return out
    }

    func TestPassesACorrectParser(t *testing.T) {
    	root := check(correct)
    	for _, s := range failed(root) {
    		t.Errorf("subtest %q failed against a correct parser: %s", s.name, s.failures[0])
    	}
    	if len(root.failures) > 0 {
    		t.Errorf("the test reported %q outside any subtest against a correct parser", root.failures[0])
    	}
    }

    func TestRunsEachCaseAsANamedSubtest(t *testing.T) {
    	root := check(correct)
    	if n := len(root.subtests); n < 12 {
    		t.Fatalf("CheckParseVersion ran %d subtests, want one for each of the 12 cases", n)
    	}
    	seen := map[string]bool{}
    	for i, s := range root.subtests {
    		if strings.TrimSpace(s.name) == "" {
    			t.Errorf("subtest %d has no name; give each case a name go test -run can select", i)
    		}
    		if seen[s.name] {
    			t.Errorf("two subtests are named %q; each case needs its own name", s.name)
    		}
    		seen[s.name] = true
    		if len(s.inputs) != 1 {
    			t.Errorf("subtest %q called the parser %d times, want once: one case per subtest", s.name, len(s.inputs))
    		}
    	}
    }

    // requireCaught checks that a broken parser fails at least one subtest, that
    // failures are reported in the subtest that found them, and that every
    // failure message quotes the input that subtest parsed.
    func requireCaught(t *testing.T, bug string, parse func(string) (Version, error)) {
    	t.Helper()
    	root := check(parse)
    	if len(root.failures) > 0 {
    		t.Errorf("a failure was reported on the parent test, not in a subtest: %q", root.failures[0])
    	}
    	bad := failed(root)
    	if len(bad) == 0 {
    		t.Fatalf("no subtest failed against a parser that %s", bug)
    	}
    	for _, s := range bad {
    		if len(s.inputs) == 0 {
    			continue
    		}
    		in := strconv.Quote(s.inputs[0])
    		for _, msg := range s.failures {
    			if !strings.Contains(msg, in) {
    				t.Errorf("subtest %q reported %q, which does not quote its input %s", s.name, msg, in)
    			}
    		}
    	}
    }

    func TestCatchesAParserThatDropsThePrerelease(t *testing.T) {
    	requireCaught(t, "drops the prerelease", dropsPrerelease)
    }

    func TestCatchesAParserThatAcceptsALeadingV(t *testing.T) {
    	requireCaught(t, `accepts "v1.2.3"`, acceptsLeadingV)
    }

    func TestCatchesAParserThatSwapsMinorAndPatch(t *testing.T) {
    	requireCaught(t, "swaps MINOR and PATCH", swapsMinorAndPatch)
    }
forbid:
  - pattern: '"reflect"'
    message: "reflect.DeepEqual reports nil and empty as different and prints values nobody can compare by eye. Compare with cmp.Diff(want, got) and print the diff labelled (-want +got)."
  - pattern: '(?s)\.Run\(.*\.Run\('
    message: "Each case should be a row in a table, run by one t.Run inside one loop, not a hand-written subtest."
hints:
  - "Start with the table type: an anonymous struct with `name`, `in`, `want Version` and `wantErr bool`, and one row per existing block. The error rows leave `want` as the zero Version."
  - "Inside the loop, call `t.Run(tc.name, func(t T) { … })`. Inside it, the `t` is the subtest's: report failures there, not on the outer `t`."
  - "Check the error first. If `err != nil` does not match `tc.wantErr`, report it with the input and stop that case with `return`, since its value means nothing; otherwise compare `cmp.Diff(tc.want, got)`."
```

## Senior signals

- You write a Go test as a table of named cases and one `t.Run` loop, and you can rerun a single failing row by name.
- Your failure messages name the call, its inputs, what it got and what was wanted, in that order, so a stranger can debug them from CI output alone.
- You choose `Errorf` or `Fatalf` deliberately, never call `Fatal` from another goroutine, and mark helpers with `t.Helper`.
- You know that `defer` runs before parallel subtests and use `t.Cleanup`, `t.TempDir` and `t.Context` for a test's resources.
- You compare with `cmp.Diff` and name the options the contract needs, and you compare errors with `errors.Is`, never by text.
- You treat golden files and coverage as tools with a failure mode: a regenerated golden file is reviewed as code, and a coverage number is a map of untested branches, not a score.
- You can argue both sides of the testify question from the FAQ, Google's guide and the ecosystem's numbers, and you follow a codebase's existing convention rather than mixing styles.

## Check yourself

```quiz
- q: |-
    What does `go test` report for this test?

    ```go
    func TestQueries(t *testing.T) {
    	db := openTestDB(t)
    	defer db.Close()
    	for _, q := range []string{"by-id", "by-email"} {
    		t.Run(q, func(t *testing.T) {
    			t.Parallel()
    			if err := db.Query(q); err != nil {
    				t.Errorf("Query(%q): %v", q, err)
    			}
    		})
    	}
    }
    ```
  options: ["One subtest fails at random, because the two share one connection", "It does not compile: a closure cannot capture `db` in a parallel subtest", "Both subtests fail: the database is already closed when they run", "Both subtests pass, because the deferred Close waits for them"]
  answer: 2
  explanation: >-
    A parallel subtest pauses until its parent's function returns, and the parent's deferred db.Close runs as that function returns, so both queries ran against a closed database and both failed with "sql: database is closed". Nothing makes defer wait for subtests; t.Cleanup(db.Close), registered in the parent or inside openTestDB, runs after the test and all its subtests have finished.
- q: >-
    A table has rows named `suffix`, `suffix longer than resource` and `two ranges`. Which subtests does `go test -run 'TestParseRange/suffix'` run?
  options: ["None, because names with spaces cannot be selected", "Only `TestParseRange/suffix`, the exact name", "`suffix` and `suffix_longer_than_resource`", "All three, because a subtest pattern matches any row"]
  answer: 2
  explanation: >-
    -run splits the pattern on slashes and matches each element as an unanchored regular expression against that level's name, so suffix matches both suffix and suffix_longer_than_resource (spaces in names become underscores). To select one row, anchor it: 'TestParseRange/^suffix$'.
- q: |-
    What does this program print?

    ```go
    func main() {
    	var want []string // the test's table leaves want unset: nil
    	got := strings.Fields("   ")
    	fmt.Println(reflect.DeepEqual(got, want), cmp.Equal(got, want))
    }
    ```
  options: ["`false false`", "`false true`", "`true false`", "`true true`"]
  answer: 0
  explanation: >-
    strings.Fields returns an empty, non-nil slice, and the unset want is nil. reflect.DeepEqual treats nil and empty slices as different, and so does cmp.Equal by default; the difference is that cmp.Diff shows nil against {} where a DeepEqual message prints [] and [], and that cmpopts.EquateEmpty() states on the page that empty equals empty.
- q: |-
    A reviewer reads this check. Which change do they ask for?

    ```go
    	_, err = ParseRange("items=0-1", 1000)
    	if err == nil || err.Error() != `malformed range: "items=0-1"` {
    		t.Fatal("expected an error")
    	}
    ```
  options: ["Compare `err` with `reflect.DeepEqual` against a new `ErrMalformed`", "Use `errors.Is(err, ErrMalformed)` and a message with the input and the error", "Use `t.Error` so the test continues after a wrong error", "Use `strings.Contains(err.Error(), \"malformed\")` to survive rewording"]
  answer: 1
  explanation: >-
    Comparing error text ties the test to wording that callers do not depend on, and wrapping with %w means the text includes the input anyway; errors.Is matches the sentinel through the wrapping, which is what callers do. The message should say what was parsed, what error came back and which was wanted. Contains is the same string coupling with a looser match, and DeepEqual against a fresh error value never matches a wrapped one.
- q: |-
    What is wrong with this test, and what reports it?

    ```go
    	for i := range 4 {
    		wg.Add(1)
    		go func() {
    			defer wg.Done()
    			if _, err := strconv.Atoi(strconv.Itoa(i)); err != nil {
    				t.Fatalf("Atoi: %v", err) // wrong goroutine
    			}
    		}()
    	}
    ```
  options: ["Nothing: Fatalf is safe from any goroutine, like Errorf", "Fatalf would stop only that goroutine; `go vet` reports the call", "The loop variable `i` is shared; `go vet` reports the capture", "Fatalf would deadlock wg.Wait; only the race detector reports it"]
  answer: 1
  explanation: >-
    FailNow, which Fatalf calls, must run on the test's own goroutine: it calls runtime.Goexit, so from another goroutine it marks the test failed but ends only that goroutine, and the test function runs on past the failure. go vet's testinggoroutine check reports "call to (*testing.T).Fatalf from a non-test goroutine". Errorf is safe from any goroutine, and since Go 1.22 each iteration has its own i. wg.Wait still returns, because the deferred Done runs when Goexit unwinds.
```
