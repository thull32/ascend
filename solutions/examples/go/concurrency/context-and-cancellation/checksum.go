// Command checksum checks for cancellation between units of CPU work, where
// there is no channel to wait on.
package main

import (
	"context"
	"fmt"
	"hash/crc32"
	"time"
)

// Checksum hashes every block, checking between blocks whether to stop.
func Checksum(ctx context.Context, blocks [][]byte) (uint32, error) {
	h := crc32.NewIEEE()
	for i, b := range blocks {
		if err := ctx.Err(); err != nil {
			return 0, fmt.Errorf("checksum stopped at block %d of %d: %w", i, len(blocks), err)
		}
		h.Write(b)
	}
	return h.Sum32(), nil
}

func main() {
	blocks := make([][]byte, 100_000)
	for i := range blocks {
		blocks[i] = make([]byte, 64<<10)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()
	_, err := Checksum(ctx, blocks)
	fmt.Println(err)
}
