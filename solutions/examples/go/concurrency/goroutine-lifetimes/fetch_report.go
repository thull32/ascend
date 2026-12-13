package report

import (
	"context"
	"sync"
)

type Report struct{ ID string }

type Result struct {
	Report Report
	Err    error
}

// FetchReportAsync is the habit: it starts a goroutine the caller cannot see.
// The caller must receive exactly once, or the goroutine blocks forever.
func FetchReportAsync(ctx context.Context, id string) <-chan Result {
	ch := make(chan Result)
	go func() {
		r, err := FetchReport(ctx, id)
		ch <- Result{r, err}
	}()
	return ch
}

// FetchReport is the idiom: it returns when the work is done.
func FetchReport(ctx context.Context, id string) (Report, error) {
	return Report{ID: id}, ctx.Err() // stands in for a network call
}

// FetchAll adds the concurrency at the call site, where its lifetime is
// visible: every goroutine has finished when FetchAll returns.
func FetchAll(ctx context.Context, ids []string) ([]Report, []error) {
	reports := make([]Report, len(ids))
	errs := make([]error, len(ids))
	var wg sync.WaitGroup
	for i, id := range ids {
		wg.Go(func() {
			reports[i], errs[i] = FetchReport(ctx, id)
		})
	}
	wg.Wait()
	return reports, errs
}
