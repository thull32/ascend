// Command lines_sentinel is the lesson's opening habit: a producer goroutine
// feeding a buffered channel, with an in-band sentinel for "no more lines".
package main

import (
	"bufio"
	"fmt"
	"io"
	"strings"
)

// lines sends each line of r on the returned channel, then "" to say it has finished.
func lines(r io.Reader) chan string {
	ch := make(chan string, 100) // a queue, big enough that the reader never waits
	go func() {
		sc := bufio.NewScanner(r)
		for sc.Scan() {
			ch <- sc.Text()
		}
		ch <- "" // sentinel: no more lines
	}()
	return ch
}

func main() {
	conf := "host=db1\nport=5432\n\n# replica\nhost=db2\n"
	ch := lines(strings.NewReader(conf))
	for {
		line := <-ch
		if line == "" {
			break
		}
		fmt.Println(line)
	}
}
