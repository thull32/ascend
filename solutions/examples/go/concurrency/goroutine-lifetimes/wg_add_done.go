// aux: the input of the lesson's `go fix -diff` transcript, whose hunk line numbers it keeps
package fixme

import "sync"

func All(fs []func()) {
	var wg sync.WaitGroup
	for _, f := range fs {
		wg.Add(1)
		go func() {
			defer wg.Done()
			f()
		}()
	}
	wg.Wait()
}
