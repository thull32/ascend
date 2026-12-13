package exercise

import (
	"errors"
	"fmt"
	"strconv"
	"strings"
)

// MaxLines is the most lines one invoice may have.
const MaxLines = 100

// ErrNotFound is returned by Find when no invoice has the ID.
var ErrNotFound = errors.New("invoice not found")

// A LineItem is one line of an invoice.
type LineItem struct {
	ProductURL string
	Quantity   int
	UnitCents  int64
}

// An Invoice is a bill for one customer.
type Invoice struct {
	ID         string
	CustomerID string
	Lines      []LineItem
}

// Total returns the invoice total in cents.
func (inv *Invoice) Total() int64 {
	var total int64
	for _, l := range inv.Lines {
		total += int64(l.Quantity) * l.UnitCents
	}
	return total
}

// ParseInvoice parses "id;customer;url*quantity@cents;..." into an invoice.
func ParseInvoice(text string) (*Invoice, error) {
	fields := strings.Split(text, ";")
	if len(fields) < 2 {
		return nil, fmt.Errorf("malformed invoice %q", text)
	}
	inv := &Invoice{ID: fields[0], CustomerID: fields[1]}
	for _, raw := range fields[2:] {
		line, err := parseLine(raw)
		if err != nil {
			return nil, err
		}
		inv.Lines = append(inv.Lines, line)
	}
	return inv, nil
}

func parseLine(raw string) (LineItem, error) {
	url, rest, ok1 := strings.Cut(raw, "*")
	qty, cents, ok2 := strings.Cut(rest, "@")
	if !ok1 || !ok2 {
		return LineItem{}, fmt.Errorf("malformed line %q", raw)
	}
	q, err := strconv.Atoi(qty)
	if err != nil {
		return LineItem{}, fmt.Errorf("bad quantity in %q: %w", raw, err)
	}
	c, err := strconv.ParseInt(cents, 10, 64)
	if err != nil {
		return LineItem{}, fmt.Errorf("bad price in %q: %w", raw, err)
	}
	return LineItem{ProductURL: url, Quantity: q, UnitCents: c}, nil
}

// An InvoiceStore keeps invoices in memory.
type InvoiceStore struct {
	invoices map[string]*Invoice
}

// NewInvoiceStore returns an empty store.
func NewInvoiceStore() *InvoiceStore {
	return &InvoiceStore{invoices: make(map[string]*Invoice)}
}

// Add stores inv, refusing an invoice with more than MaxLines lines.
func (s *InvoiceStore) Add(inv *Invoice) error {
	if len(inv.Lines) > MaxLines {
		return fmt.Errorf("invoice %s has %d lines; the maximum is %d", inv.ID, len(inv.Lines), MaxLines)
	}
	s.invoices[inv.ID] = inv
	return nil
}

// Find returns the invoice with the given ID, or ErrNotFound.
func (s *InvoiceStore) Find(id string) (*Invoice, error) {
	inv, ok := s.invoices[id]
	if !ok {
		return nil, ErrNotFound
	}
	return inv, nil
}
