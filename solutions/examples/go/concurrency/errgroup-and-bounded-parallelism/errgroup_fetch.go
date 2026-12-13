// Command errgroup_fetch runs the lesson's idiom: the same fan-out as
// handrolled.go, written with errgroup.WithContext and SetLimit. It prints
// what each call returned, how long it took and how many fetches ran to the
// end or were cancelled.
package main

import (
	"context"
	"errors"
	"fmt"
	"sync/atomic"
	"time"

	"golang.org/x/sync/errgroup"
)

type Profile struct{ ID, Name string }

var errNotFound = errors.New("not found")

var completed, cancelled atomic.Int32

// fetchProfile stands in for a network call: ids starting with "x" fail
// after 5ms, the others answer after 10ms.
func fetchProfile(ctx context.Context, id string) (Profile, error) {
	d := 10 * time.Millisecond
	if id[0] == 'x' {
		d = 5 * time.Millisecond
	}
	select {
	case <-time.After(d):
	case <-ctx.Done():
		cancelled.Add(1)
		return Profile{}, ctx.Err()
	}
	completed.Add(1)
	if id[0] == 'x' {
		return Profile{}, errNotFound
	}
	return Profile{ID: id, Name: "user " + id}, nil
}

// FetchAll fetches every profile, at most limit at a time, and returns them
// in the order of ids, or the first error.
func FetchAll(ctx context.Context, ids []string, limit int) ([]Profile, error) {
	g, ctx := errgroup.WithContext(ctx)
	g.SetLimit(limit)
	profiles := make([]Profile, len(ids))
	for i, id := range ids {
		g.Go(func() error {
			p, err := fetchProfile(ctx, id)
			if err != nil {
				return fmt.Errorf("profile %s: %w", id, err)
			}
			profiles[i] = p // each goroutine writes only its own element
			return nil
		})
	}
	if err := g.Wait(); err != nil {
		return nil, err
	}
	return profiles, nil
}

func main() {
	for _, ids := range [][]string{
		{"a", "b", "c", "d"},
		{"a", "x1", "c", "x2", "e", "f"},
	} {
		completed.Store(0)
		cancelled.Store(0)
		start := time.Now()
		ps, err := FetchAll(context.Background(), ids, 2)
		fmt.Printf("%v %v\n  took %v; fetches completed %d, cancelled %d\n",
			ps, err, time.Since(start).Round(time.Millisecond), completed.Load(), cancelled.Load())
	}
}
