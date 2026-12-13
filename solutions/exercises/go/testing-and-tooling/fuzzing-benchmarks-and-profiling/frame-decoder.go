package exercise

import (
	"encoding/binary"
	"errors"
	"fmt"
	"math"
)

var (
	errTooLong   = errors.New("frame longer than 65535 bytes")
	errTruncated = errors.New("input ends inside a frame")
)

// Encode writes each frame as a two-byte big-endian length followed by the
// frame's bytes.
func Encode(frames [][]byte) ([]byte, error) {
	var out []byte
	for i, f := range frames {
		if len(f) > math.MaxUint16 {
			return nil, fmt.Errorf("frame %d: %w", i, errTooLong)
		}
		out = binary.BigEndian.AppendUint16(out, uint16(len(f)))
		out = append(out, f...)
	}
	return out, nil
}

// Decode splits b back into the frames Encode wrote. The frames share
// memory with b.
func Decode(b []byte) ([][]byte, error) {
	var frames [][]byte
	for len(b) > 0 {
		if len(b) < 2 {
			return nil, fmt.Errorf("length header: %w", errTruncated)
		}
		n := int(binary.BigEndian.Uint16(b))
		b = b[2:]
		if n > len(b) {
			return nil, fmt.Errorf("frame of %d bytes with %d left: %w", n, len(b), errTruncated)
		}
		frames = append(frames, b[:n])
		b = b[n:]
	}
	return frames, nil
}
