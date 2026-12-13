package ranges

import (
	"errors"
	"fmt"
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
			out = append(out, Range{max(size-n, 0), size}) // bug: one past the end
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
