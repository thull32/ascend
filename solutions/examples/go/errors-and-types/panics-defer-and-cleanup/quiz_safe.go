package jobs

import "log"

type Job interface{ Run() }

// RunAll runs every job, so that one bad job cannot stop the others.
func RunAll(jobs []Job) {
	for _, j := range jobs {
		func() {
			defer func() { recover() }()
			j.Run()
		}()
	}
	log.Printf("ran %d jobs", len(jobs))
}
