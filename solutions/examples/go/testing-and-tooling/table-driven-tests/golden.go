package ranges

import (
	"errors"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
)

// Range is an inclusive byte range of a resource.
type Range struct {
	Start, End int64
}

var (
	ErrMalformed     = errors.New("malformed range")
	ErrUnsatisfiable = errors.New("range not satisfiable")
)

// ParseRange parses an HTTP Range header such as "bytes=0-499,-100" for a
// resource of size bytes (RFC 9110, section 14.1.2, simplified).
func ParseRange(header string, size int64) ([]Range, error) {
	specs, ok := strings.CutPrefix(header, "bytes=")
	if !ok {
		return nil, fmt.Errorf("%w: %q", ErrMalformed, header)
	}
	var out []Range
	for spec := range strings.SplitSeq(specs, ",") {
		first, last, ok := strings.Cut(strings.TrimSpace(spec), "-")
		if !ok {
			return nil, fmt.Errorf("%w: %q", ErrMalformed, spec)
		}
		if first == "" { // "-n": the last n bytes
			n, err := strconv.ParseInt(last, 10, 64)
			if err != nil || n <= 0 {
				return nil, fmt.Errorf("%w: %q", ErrMalformed, spec)
			}
			out = append(out, Range{max(size-n, 0), size - 1})
			continue
		}
		start, err := strconv.ParseInt(first, 10, 64)
		if err != nil {
			return nil, fmt.Errorf("%w: %q", ErrMalformed, spec)
		}
		end := size - 1
		if last != "" {
			if end, err = strconv.ParseInt(last, 10, 64); err != nil || end < start {
				return nil, fmt.Errorf("%w: %q", ErrMalformed, spec)
			}
		}
		if start >= size {
			continue // this part is unsatisfiable; another may not be
		}
		out = append(out, Range{start, min(end, size-1)})
	}
	if len(out) == 0 {
		return nil, ErrUnsatisfiable
	}
	return out, nil
}

// ContentRanges renders the Content-Range line for each range.
func ContentRanges(rs []Range, size int64) string {
	var b strings.Builder
	for _, r := range rs {
		fmt.Fprintf(&b, "Content-Range: bytes %d-%d/%d\n", r.Start, r.End, size)
	}
	return b.String()
}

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
