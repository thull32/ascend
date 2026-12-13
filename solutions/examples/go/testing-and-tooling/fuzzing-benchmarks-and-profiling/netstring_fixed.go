// Package netstring is the lesson's fixed decoder: a strict length parser and
// the off-by-one corrected. It survived 60 seconds of fuzzing (9.6 million
// inputs) with the FuzzDecode target from netstring_bug.go.
package netstring

import (
	"bytes"
	"errors"
	"strconv"
)

var (
	errLength    = errors.New("netstring: bad length")
	errTruncated = errors.New("netstring: truncated")
	errComma     = errors.New("netstring: missing comma")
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
		return nil, nil, errLength
	}
	n, err := parseLen(b[:colon])
	if err != nil {
		return nil, nil, err
	}
	body := b[colon+1:]
	if n >= len(body) { // the comma must fit too
		return nil, nil, errTruncated
	}
	if body[n] != ',' {
		return nil, nil, errComma
	}
	return body[:n], body[n+1:], nil
}

// parseLen accepts only what Encode writes: one to nine decimal digits, no
// sign, no leading zero. strconv.Atoi also accepts "-1", "+5" and "05".
func parseLen(digits []byte) (int, error) {
	if len(digits) == 0 || len(digits) > 9 || (digits[0] == '0' && len(digits) > 1) {
		return 0, errLength
	}
	n := 0
	for _, c := range digits {
		if c < '0' || c > '9' {
			return 0, errLength
		}
		n = n*10 + int(c-'0')
	}
	return n, nil
}
