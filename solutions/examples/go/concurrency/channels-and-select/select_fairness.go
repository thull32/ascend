// Command select_fairness shows that select chooses at random among ready
// cases: it neither starves a case nor honours the order cases are written in.
package main

import "fmt"

// drain handles work until done is closed and reports how many items it
// handled. The work channel always has an item ready.
func drain(done <-chan struct{}, work chan int) int {
	handled := 0
	for {
		work <- 1
		select {
		case <-done:
			return handled
		case <-work:
			handled++
		}
	}
}

// drainDoneFirst checks done on its own before waiting on both channels, so
// a closed done always wins.
func drainDoneFirst(done <-chan struct{}, work chan int) int {
	handled := 0
	for {
		work <- 1
		select {
		case <-done:
			return handled
		default:
		}
		select {
		case <-done:
			return handled
		case <-work:
			handled++
		}
	}
}

func main() {
	a, b := make(chan int, 1), make(chan int, 1)
	first, second := 0, 0
	for range 100_000 {
		a <- 1
		b <- 1
		select { // both cases are ready on every iteration
		case <-a:
			first++
			<-b
		case <-b:
			second++
			<-a
		}
	}
	fmt.Println("first case chosen:", first, "second case chosen:", second)

	for _, v := range []struct {
		name string
		f    func(<-chan struct{}, chan int) int
	}{{"drain", drain}, {"drainDoneFirst", drainDoneFirst}} {
		total, most := 0, 0
		for range 10_000 {
			done := make(chan struct{})
			close(done) // closed before the loop starts
			n := v.f(done, make(chan int, 1))
			total += n
			most = max(most, n)
		}
		fmt.Printf("%s: items handled after done was closed: %.2f on average, %d at most\n", v.name, float64(total)/10_000, most)
	}
}
