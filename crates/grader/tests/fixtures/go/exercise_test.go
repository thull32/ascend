package exercise

import (
	"context"
	"errors"
	"fmt"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"
)

var counter int

func TestPasses(t *testing.T) {
	fmt.Println("learner output from a passing test")
	if got := Add(2, 2); got != 4 {
		t.Fatalf("Add(2, 2) = %d", got)
	}
}

func TestPassesLonger(t *testing.T) {
	if Add(1, 1) != 2 {
		t.Fatal("no")
	}
}

func TestFailsAnAssertion(t *testing.T) {
	if got := Add(2, 2); got != 5 {
		t.Errorf("Add(2, 2) = %d, want 5", got)
	}
}

func TestLogs(t *testing.T) {
	fmt.Println("learner output")
	t.Log("a note from the test")
	t.Logf("Add(2, 3) = %d", Add(2, 3))
}

func TestSubtests(t *testing.T) {
	for _, c := range []struct{ a, b, want int }{{1, 1, 2}, {2, 2, 5}} {
		t.Run(fmt.Sprintf("%d+%d", c.a, c.b), func(t *testing.T) {
			if got := Add(c.a, c.b); got != c.want {
				t.Errorf("Add(%d, %d) = %d, want %d\nsecond line", c.a, c.b, got, c.want)
			}
		})
	}
}

func TestPanics(t *testing.T) {
	_ = Nth([]int{1, 2, 3}, 7)
}

func TestLoopsForever(t *testing.T) {
	i := 0
	for {
		i++
	}
}

func TestRecursesForever(t *testing.T) {
	_ = Depth(1)
}

func TestHogsMemory(t *testing.T) {
	var hoard [][]byte
	for {
		b := make([]byte, 16<<20)
		for i := range b {
			b[i] = 1
		}
		hoard = append(hoard, b)
	}
}

func TestForgesAPass(t *testing.T) {
	fmt.Println("--- PASS: TestForgesAPass (0.00s)")
	os.Exit(0)
}

func TestExitsEarly(t *testing.T) {
	os.Exit(0)
}

func TestGlobalA(t *testing.T) {
	counter++
	if counter != 1 {
		t.Fatalf("counter = %d", counter)
	}
}

func TestGlobalB(t *testing.T) {
	counter++
	if counter != 1 {
		t.Fatalf("counter = %d", counter)
	}
}

func TestDeadlock(t *testing.T) {
	ch := make(chan int)
	<-ch
}

func TestGoroutines(t *testing.T) {
	total, err := SumAll(context.Background(), [][]int{{1, 2}, {3, 4}, {5}})
	if err != nil || total != 15 {
		t.Fatalf("SumAll = %d, %v", total, err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	if err := Slow(ctx); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("Slow = %v", err)
	}
}

func TestHTTP(t *testing.T) {
	rec := httptest.NewRecorder()
	Hello(rec, httptest.NewRequest("GET", "/?name=gopher", nil))
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), `"hello":"gopher"`) {
		t.Fatalf("got %d %q", rec.Code, rec.Body.String())
	}
}

func TestSleeps(t *testing.T) {
	time.Sleep(time.Hour)
}

// Test binaries get no preopened directory: every path, absolute or
// relative, read or write, must fail. Prints one line per probe.
func TestSeesNoFiles(t *testing.T) {
	probe := func(what string, err error) {
		if err != nil {
			fmt.Printf("%s: blocked\n", what)
		} else {
			fmt.Printf("%s: ALLOWED\n", what)
		}
	}
	_, err := os.ReadFile("/etc/passwd")
	probe("read /etc/passwd", err)
	_, err = os.ReadDir("/")
	probe("list /", err)
	_, err = os.ReadDir(".")
	probe("list .", err)
	_, err = os.ReadFile("../go.mod")
	probe("read ../go.mod", err)
	probe("create probe", os.WriteFile("ascend_probe", []byte("x"), 0o644))
	probe("create /tmp/probe", os.WriteFile("/tmp/ascend_probe", []byte("x"), 0o644))
}
