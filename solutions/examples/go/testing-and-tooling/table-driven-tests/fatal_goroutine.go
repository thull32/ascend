package ranges

import (
	"strconv"
	"sync"
	"testing"
)

func TestParseConcurrently(t *testing.T) {
	var wg sync.WaitGroup
	for i := range 4 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if _, err := strconv.Atoi(strconv.Itoa(i)); err != nil {
				t.Fatalf("Atoi: %v", err) // wrong goroutine
			}
		}()
	}
	wg.Wait()
}
