// Package netstring is the lesson's first version of a netstring decoder:
// table tests that pass, and the bugs `go test -fuzz=FuzzDecode` found in it.
// In a real module the tests and the fuzz target live in netstring_test.go.
package netstring

import (
	"bytes"
	"errors"
	"fmt"
	"strconv"
	"testing"
)

// Encode returns field as a netstring.
func Encode(field []byte) []byte {
	out := strconv.AppendInt(nil, int64(len(field)), 10)
	out = append(out, ':')
	out = append(out, field...)
	return append(out, ',')
}

// Decode reads one netstring from the front of b and returns its contents
// and whatever follows it.
func Decode(b []byte) (field, rest []byte, err error) {
	colon := bytes.IndexByte(b, ':')
	if colon < 0 {
		return nil, nil, errors.New("netstring: missing length")
	}
	n, err := strconv.Atoi(string(b[:colon]))
	if err != nil {
		return nil, nil, fmt.Errorf("netstring: bad length: %w", err)
	}
	body := b[colon+1:]
	if n > len(body) {
		return nil, nil, errors.New("netstring: truncated")
	}
	if body[n] != ',' {
		return nil, nil, errors.New("netstring: missing comma")
	}
	return body[:n], body[n+1:], nil
}

func TestDecode(t *testing.T) {
	tests := []struct {
		in, field, rest string
		wantErr         bool
	}{
		{in: "5:hello,", field: "hello"},
		{in: "0:,", field: ""},
		{in: "3:abc,1:d,", field: "abc", rest: "1:d,"},
		{in: "9:hello,", wantErr: true},
		{in: "x:hello,", wantErr: true},
		{in: "hello", wantErr: true},
	}
	for _, tt := range tests {
		field, rest, err := Decode([]byte(tt.in))
		if (err != nil) != tt.wantErr {
			t.Errorf("Decode(%q) error = %v, want error: %v", tt.in, err, tt.wantErr)
			continue
		}
		if string(field) != tt.field || string(rest) != tt.rest {
			t.Errorf("Decode(%q) = %q, %q; want %q, %q", tt.in, field, rest, tt.field, tt.rest)
		}
	}
}

func FuzzDecode(f *testing.F) {
	f.Add([]byte("5:hello,"))
	f.Add([]byte("0:,"))
	f.Add([]byte("3:abc,1:d,"))
	f.Fuzz(func(t *testing.T, in []byte) {
		field, rest, err := Decode(in)
		if err != nil {
			return // rejecting input is fine; panicking is not
		}
		// Whatever Decode accepts, Encode must write back byte for byte.
		again := append(Encode(field), rest...)
		if !bytes.Equal(again, in) {
			t.Errorf("Decode(%q) = %q, %q; Encode gives back %q", in, field, rest, again)
		}
	})
}
