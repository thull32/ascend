//go:build go1.21

package ranges

import "testing"

func TestEven(t *testing.T) {
	for _, v := range []int{1, 2, 4, 6} {
		t.Run("", func(t *testing.T) {
			t.Parallel()
			if v%2 != 0 {
				t.Errorf("%d is odd", v)
			}
			t.Log("checked", v)
		})
	}
}
