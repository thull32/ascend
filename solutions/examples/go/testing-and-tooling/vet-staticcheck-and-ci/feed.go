// Package feed is the golangci-lint example: go vet and staticcheck report
// nothing, and errcheck, bodyclose and errorlint each find a bug.
package feed

import (
	"bufio"
	"io"
	"net/http"
	"os"
)

// Fetch downloads url and returns its first line.
func Fetch(url string) (string, error) {
	resp, err := http.Get(url)
	if err != nil {
		return "", err
	}
	line, err := bufio.NewReader(resp.Body).ReadString('\n')
	if err == io.EOF {
		return line, nil
	}
	return line, err
}

// Save writes the feed to path.
func Save(path, data string) error {
	f, err := os.Create(path)
	if err != nil {
		return err
	}
	f.WriteString(data)
	return f.Close()
}
