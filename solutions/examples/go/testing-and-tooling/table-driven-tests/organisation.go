package ranges

import (
	"log"
	"os"
	"strconv"
	"strings"
	"testing"
)

// Range is an inclusive byte range of a resource.
type Range struct {
	Start, End int64
}

// export_test.go is compiled only with the package's tests, so black-box
// tests in package ranges_test can reach an unexported function through it.
var ParseSpec = parseSpec

func parseSpec(spec string) (first, last string, ok bool) {
	return strings.Cut(strings.TrimSpace(spec), "-")
}

// corpusDir holds files shared by every test in the package.
var corpusDir string

func TestMain(m *testing.M) {
	dir, err := os.MkdirTemp("", "ranges-corpus")
	if err != nil {
		log.Fatal(err)
	}
	defer os.RemoveAll(dir) // runs: TestMain returns, then the wrapper exits
	corpusDir = dir
	m.Run()
}

// resource is a fixture: a plain function that returns what a test needs.
func resource(size int) []byte {
	return []byte(strings.Repeat("x", size))
}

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

func TestSpecBounds(t *testing.T) {
	first, last, ok := ParseSpec("0-499")
	if !ok {
		t.Fatalf("ParseSpec(%q) found no dash", "0-499")
	}
	if got := mustAtoi(t, last) - mustAtoi(t, first) + 1; got != int64(len(resource(500))) {
		t.Errorf("range 0-499 covers %d bytes, want 500", got)
	}
}

func BenchmarkMustAtoi(b *testing.B) {
	for b.Loop() {
		mustAtoi(b, "499")
	}
}
