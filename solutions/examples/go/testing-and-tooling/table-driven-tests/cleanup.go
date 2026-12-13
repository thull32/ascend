package ranges

import (
	"fmt"
	"testing"
)

func TestTeardownOrder(t *testing.T) {
	defer fmt.Println("defer: TestTeardownOrder's function returned")
	t.Cleanup(func() { fmt.Println("cleanup: the test and all its subtests finished") })
	for _, name := range []string{"first", "second"} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			fmt.Println("subtest", name, "running")
		})
	}
	fmt.Println("loop done")
}
