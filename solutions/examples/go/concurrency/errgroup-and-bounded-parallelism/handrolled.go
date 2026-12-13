// Command handrolled runs the lesson's opening example: a fan-out built from
// a WaitGroup, an error channel, a mutex around a results slice and a
// semaphore channel. With two failing ids it never returns.
package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"sync"
	"time"
)

type Profile struct{ ID, Name string }

var errNotFound = errors.New("not found")

// fetchProfile stands in for a network call: ids starting with "x" fail.
func fetchProfile(ctx context.Context, id string) (Profile, error) {
	select {
	case <-time.After(10 * time.Millisecond):
	case <-ctx.Done():
		return Profile{}, ctx.Err()
	}
	if id[0] == 'x' {
		return Profile{}, errNotFound
	}
	return Profile{ID: id, Name: "user " + id}, nil
}

// FetchAll fetches every profile, at most limit at a time, and returns them
// in the order of ids, or the first error.
func FetchAll(ctx context.Context, ids []string, limit int) ([]Profile, error) {
	var (
		wg       sync.WaitGroup
		mu       sync.Mutex
		profiles []Profile
		errc     = make(chan error, 1)
		sem      = make(chan struct{}, limit)
	)
	for _, id := range ids {
		wg.Add(1)
		go func() {
			defer wg.Done()
			sem <- struct{}{}
			defer func() { <-sem }()
			p, err := fetchProfile(ctx, id)
			if err != nil {
				errc <- err
				return
			}
			mu.Lock()
			profiles = append(profiles, p)
			mu.Unlock()
		}()
	}
	wg.Wait()
	close(errc)
	if err := <-errc; err != nil {
		return nil, err
	}
	return profiles, nil
}

func main() {
	ids := []string{"a", "b", "c", "d"}
	if len(os.Args) > 1 {
		ids = os.Args[1:]
	}
	ps, err := FetchAll(context.Background(), ids, 2)
	fmt.Println(ps, err)
}
