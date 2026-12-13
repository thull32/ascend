// Package storetest checks that a store keeps the contract that api.Store
// documents. Each store's tests call Run, so the in-memory store and the
// Postgres store are held to the same behaviour.
package storetest

import (
	"testing"
	"time"

	"example.com/jobq/internal/api"
)

// Run tests s, which must back failed jobs off from the given base. Every
// test uses queues of its own, so s may hold other data and Run may run
// alongside other tests.
func Run(t *testing.T, s api.Store, backoff time.Duration) {
	// TODO(milestone 3): a table of subtests, one per behaviour of api.Store:
	// enqueue and get, idempotency (also concurrent), cancel, claim order,
	// lease expiry, a whole lifecycle, concurrent claims that neither share
	// nor wait, stats. Then delete this Skip: until then, the stores' tests
	// check nothing.
	t.Skip("TODO(milestone 3): the store contract is not written yet")
}
