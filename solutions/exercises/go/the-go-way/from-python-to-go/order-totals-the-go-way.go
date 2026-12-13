package exercise

import (
	"fmt"
	"strconv"
	"strings"
)

// ParseError reports a line of an order export that could not be read.
type ParseError struct {
	Line   int // 1-based, not counting the header
	Reason string
}

func (e *ParseError) Error() string {
	return fmt.Sprintf("line %d: %s", e.Line, e.Reason)
}

type lineItem struct {
	sku        string
	quantity   int
	priceCents int
}

// parseLine parses "sku,quantity,price_cents", the n-th line of an export.
func parseLine(n int, line string) (lineItem, error) {
	fields := strings.Split(line, ",")
	if len(fields) != 3 {
		return lineItem{}, &ParseError{n, fmt.Sprintf("want 3 fields, got %d", len(fields))}
	}
	qty, err := strconv.Atoi(strings.TrimSpace(fields[1]))
	if err != nil || qty <= 0 {
		return lineItem{}, &ParseError{n, fmt.Sprintf("bad quantity %q", fields[1])}
	}
	price, err := strconv.Atoi(strings.TrimSpace(fields[2]))
	if err != nil || price < 0 {
		return lineItem{}, &ParseError{n, fmt.Sprintf("bad price %q", fields[2])}
	}
	return lineItem{sku: strings.TrimSpace(fields[0]), quantity: qty, priceCents: price}, nil
}

func parseAll(lines []string) ([]lineItem, error) {
	items := make([]lineItem, 0, len(lines))
	for i, line := range lines {
		it, err := parseLine(i+1, line)
		if err != nil {
			return nil, err
		}
		items = append(items, it)
	}
	return items, nil
}

// TotalCents returns what an order costs, given its export's lines without
// the header.
func TotalCents(lines []string) (int, error) {
	items, err := parseAll(lines)
	if err != nil {
		return 0, err
	}
	total := 0
	for _, it := range items {
		total += it.quantity * it.priceCents
	}
	return total, nil
}

// Quantities returns how many of each SKU an order contains.
func Quantities(lines []string) (map[string]int, error) {
	items, err := parseAll(lines)
	if err != nil {
		return nil, err
	}
	qty := make(map[string]int)
	for _, it := range items {
		qty[it.sku] += it.quantity
	}
	return qty, nil
}
