package main

import "context"

type Job struct{ Data []byte }

func handle(j Job) error { return nil }

func process(ctx context.Context, jobs []Job) error {
	for _, j := range jobs {
		if err := handle(j); err != nil { // about 50ms of CPU, no I/O
			return err
		}
	}
	return nil
}

func main() {
	_ = process(context.Background(), nil)
}
