package memstore_test

import (
	"testing"
	"time"

	"example.com/jobq/internal/memstore"
	"example.com/jobq/internal/storetest"
)

func TestStore(t *testing.T) {
	const backoff = 10 * time.Millisecond
	storetest.Run(t, memstore.New(backoff), backoff)
}
