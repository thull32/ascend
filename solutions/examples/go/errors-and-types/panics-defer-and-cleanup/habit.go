// Command habit is the lesson's opening: Python's `with open(...)` per batch,
// transliterated to a defer inside the loop. Run it with `ulimit -n 64`.
package main

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
)

type Batch struct {
	Name string
	Rows []string
}

func ExportAll(dir string, batches []Batch) error {
	for _, b := range batches {
		f, err := os.Create(filepath.Join(dir, b.Name))
		if err != nil {
			return err
		}
		defer f.Close() // like `with`: but it runs when ExportAll returns
		w := bufio.NewWriter(f)
		defer w.Flush()
		for _, row := range b.Rows {
			if _, err := w.WriteString(row + "\n"); err != nil {
				return err
			}
		}
	}
	return nil
}

func main() {
	dir, err := os.MkdirTemp("", "export")
	if err != nil {
		fmt.Println(err)
		return
	}
	defer os.RemoveAll(dir)
	var batches []Batch
	for i := range 100 {
		batches = append(batches, Batch{Name: fmt.Sprintf("batch-%03d.csv", i), Rows: []string{"sku,qty", "mug,2"}})
	}
	fmt.Println(ExportAll(dir, batches))
}
