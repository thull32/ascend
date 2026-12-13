// Command shared_ctx shows singleflight's shared-context edge: the load runs
// on the context of whichever caller started it, so when that caller goes
// away every caller waiting on the same key fails with it. The fix detaches
// the shared load from any one caller and lets each caller stop waiting on
// its own context.
package main

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"sync/atomic"
	"time"

	"golang.org/x/sync/singleflight"
)

// load stands in for a 50ms query that honours its context.
func load(ctx context.Context, key string) (string, error) {
	select {
	case <-time.After(50 * time.Millisecond):
		return "value of " + key, nil
	case <-ctx.Done():
		return "", ctx.Err()
	}
}

var group singleflight.Group

// GetShared is the habit: the first caller's ctx becomes everyone's ctx.
func GetShared(ctx context.Context, key string) (string, error) {
	v, err, _ := group.Do(key, func() (any, error) {
		return load(ctx, key)
	})
	if err != nil {
		return "", err
	}
	return v.(string), nil
}

// Get runs the shared load on a context no single caller can cancel, with a
// bound of its own, and lets each caller give up on its own context.
func Get(ctx context.Context, key string) (string, error) {
	ch := group.DoChan(key, func() (any, error) {
		ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 2*time.Second)
		defer cancel()
		return load(ctx, key)
	})
	select {
	case r := <-ch:
		if r.Err != nil {
			return "", r.Err
		}
		return r.Val.(string), nil
	case <-ctx.Done():
		return "", ctx.Err() // this caller stops waiting; the load goes on for the others
	}
}

// run starts one caller whose request is abandoned after 10ms, then 99
// patient callers for the same key, and counts the failures.
func run(name string, get func(context.Context, string) (string, error)) {
	var failed atomic.Int32
	var wg sync.WaitGroup
	impatient, cancel := context.WithTimeout(context.Background(), 10*time.Millisecond)
	defer cancel()
	wg.Go(func() {
		if _, err := get(impatient, "report:7"); err != nil {
			failed.Add(1)
		}
	})
	time.Sleep(time.Millisecond) // let it start the load
	var lastErr atomic.Value
	for range 99 {
		wg.Go(func() {
			if _, err := get(context.Background(), "report:7"); err != nil {
				failed.Add(1)
				lastErr.Store(err)
			}
		})
	}
	wg.Wait()
	err, _ := lastErr.Load().(error)
	fmt.Printf("%s: %d of 100 callers failed; a patient caller saw: %v (deadline exceeded: %v)\n",
		name, failed.Load(), err, errors.Is(err, context.DeadlineExceeded))
}

func main() {
	run("Do with the caller's ctx ", GetShared)
	run("DoChan, detached load    ", Get)
}
