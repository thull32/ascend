// aux: produces the log.Fatal and run transcripts the lesson describes
// Command exit shows log.Fatal skipping deferred calls, and the run pattern
// that keeps them. Pass "run" for the second.
package main

import (
	"bufio"
	"errors"
	"fmt"
	"log"
	"os"
)

func upload() error { return errors.New("upload report: connection refused") }

func fatalInMain() {
	w := bufio.NewWriter(os.Stdout)
	defer w.Flush()
	fmt.Fprintln(w, "exported 3 batches")
	if err := upload(); err != nil {
		log.Fatal(err) // os.Exit(1): the deferred Flush never runs
	}
}

func main() {
	if len(os.Args) > 1 && os.Args[1] == "run" {
		if err := run(); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	fatalInMain()
}

// run returns its error, so its deferred calls run before main exits.
func run() error {
	w := bufio.NewWriter(os.Stdout)
	defer w.Flush()
	fmt.Fprintln(w, "exported 3 batches")
	return upload()
}
