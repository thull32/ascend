package main

func numbers() <-chan int {
	out := make(chan int)
	go func() {
		defer close(out)
		for i := range 5 {
			out <- i
		}
	}()
	return out
}

func main() {
	ch := numbers()
	<-ch
	close(ch)
}
