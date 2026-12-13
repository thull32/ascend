package exercise

import (
	"errors"
	"fmt"
	"log/slog"
	"strconv"
	"strings"
)

// ErrEmptyFile is returned, possibly wrapped, for a file with no orders in it.
var ErrEmptyFile = errors.New("empty file")

// File is an orders export: one "sku,quantity" line per order.
type File struct {
	Name     string
	Contents string
}

// Order is one line of an orders file.
type Order struct {
	SKU      string
	Quantity int
}

// Importer reads orders files. Log is where the nightly job reports problems.
type Importer struct {
	Log *slog.Logger
}

// ImportAll imports every file and returns the orders from the files that
// parsed. A file that fails is reported and skipped; an empty file is skipped
// without a report.
//
// ImportAll is the boundary: it is the one place that decides what a failure
// means, so it is the one place that logs.
func (im *Importer) ImportAll(files []File) []Order {
	var all []Order
	for _, f := range files {
		orders, err := im.ImportFile(f)
		switch {
		case errors.Is(err, ErrEmptyFile):
			continue
		case err != nil:
			im.Log.Error("import skipped a file", "err", err)
			continue
		}
		all = append(all, orders...)
	}
	return all
}

// ImportFile parses every line of f. Its errors name the file and the line.
func (im *Importer) ImportFile(f File) ([]Order, error) {
	text := strings.TrimSpace(f.Contents)
	if text == "" {
		return nil, fmt.Errorf("%s: %w", f.Name, ErrEmptyFile)
	}
	var orders []Order
	for i, line := range strings.Split(text, "\n") {
		o, err := parseLine(line)
		if err != nil {
			return nil, fmt.Errorf("%s: line %d: %w", f.Name, i+1, err)
		}
		orders = append(orders, o)
	}
	return orders, nil
}

func parseLine(line string) (Order, error) {
	sku, qty, ok := strings.Cut(line, ",")
	if !ok {
		return Order{}, errors.New("missing comma")
	}
	n, err := strconv.Atoi(strings.TrimSpace(qty))
	if err != nil {
		return Order{}, fmt.Errorf("quantity: %w", err)
	}
	return Order{SKU: strings.TrimSpace(sku), Quantity: n}, nil
}
