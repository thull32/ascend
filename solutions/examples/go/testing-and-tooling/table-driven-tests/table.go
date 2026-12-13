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
