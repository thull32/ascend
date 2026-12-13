// Command pipeline builds a three-stage pipeline (emit, a fanned-out lookup,
// and a merge), and measures what is left running when the consumer returns
// early with and without closing done.
package main

import (
	"fmt"
	"runtime"
	"strconv"
	"sync"
	"time"
)

type Record struct {
	ID   int
	Name string
}

func fetch(id int) Record { return Record{ID: id, Name: "user-" + strconv.Itoa(id)} }

// emit sends each id on the returned channel, then closes it.
func emit(done <-chan struct{}, ids ...int) <-chan int {
	out := make(chan int)
	go func() {
		defer close(out)
		for _, id := range ids {
			select {
			case out <- id:
			case <-done:
				return
			}
		}
	}()
	return out
}

// lookup fans out: each of n workers takes ids from in and sends a Record on
// its own channel, which it closes when in is closed or done is.
func lookup(done <-chan struct{}, in <-chan int, n int) []<-chan Record {
	outs := make([]<-chan Record, n)
	for i := range outs {
		out := make(chan Record)
		outs[i] = out
		go func() {
			defer close(out)
			for id := range in {
				select {
				case out <- fetch(id):
				case <-done:
					return
				}
			}
		}()
	}
	return outs
}

// merge fans in: it copies every input to one channel, which it closes once
// every copier has returned.
func merge(done <-chan struct{}, ins ...<-chan Record) <-chan Record {
	out := make(chan Record)
	var wg sync.WaitGroup
	for _, in := range ins {
		wg.Go(func() {
			for r := range in {
				select {
				case out <- r:
				case <-done:
					return
				}
			}
		})
	}
	go func() {
		wg.Wait() // no copier can send on out any more
		close(out)
	}()
	return out
}

// find returns the first record named want. Returning closes done, which
// every stage selects on, so the whole pipeline winds down behind it.
func find(ids []int, want string) (Record, bool) {
	done := make(chan struct{})
	defer close(done)
	for r := range merge(done, lookup(done, emit(done, ids...), 4)...) {
		if r.Name == want {
			return r, true
		}
	}
	return Record{}, false
}

// findForgetful is find without close(done): the consumer just leaves.
func findForgetful(ids []int, want string) (Record, bool) {
	done := make(chan struct{})
	for r := range merge(done, lookup(done, emit(done, ids...), 4)...) {
		if r.Name == want {
			return r, true
		}
	}
	return Record{}, false
}

func main() {
	ids := make([]int, 1000)
	for i := range ids {
		ids[i] = i
	}
	for _, v := range []struct {
		name string
		find func([]int, string) (Record, bool)
	}{{"findForgetful", findForgetful}, {"find", find}} {
		before := runtime.NumGoroutine()
		for range 1000 {
			v.find(ids, "user-10")
		}
		time.Sleep(100 * time.Millisecond)
		fmt.Printf("%s: 1000 calls left %d goroutines running\n", v.name, runtime.NumGoroutine()-before)
	}
}
