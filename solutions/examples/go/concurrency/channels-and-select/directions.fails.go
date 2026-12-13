package main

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

func main() {
	done := make(chan struct{})
	defer close(done)
	ids := emit(done, 1, 2, 3)
	ids <- 4 // the consumer tries to add work of its own
}
