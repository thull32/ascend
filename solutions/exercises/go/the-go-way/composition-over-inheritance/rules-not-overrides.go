package exercise

import (
	"errors"
	"fmt"
)

// Payment is one row of a payments file.
type Payment struct {
	ID          string
	AmountCents int64
}

// A Rule decides whether one payment may be imported.
type Rule interface {
	Check(Payment) error
}

// RuleFunc lets an ordinary function be a Rule.
type RuleFunc func(Payment) error

// Check calls f(p).
func (f RuleFunc) Check(p Payment) error { return f(p) }

// NoRefunds rejects refunds (negative amounts), which go through a
// different system.
var NoRefunds Rule = RuleFunc(func(p Payment) error {
	if p.AmountCents < 0 {
		return fmt.Errorf("refund of %d cents", -p.AmountCents)
	}
	return nil
})

// Cap rejects payments above its value in cents, which need a manual review.
type Cap int64

// Check rejects p if it is over the cap.
func (c Cap) Check(p Payment) error {
	if p.AmountCents > int64(c) {
		return fmt.Errorf("%d cents is over the %d cent limit", p.AmountCents, int64(c))
	}
	return nil
}

// Importer loads payments into a ledger. It accepts a payment that has an ID
// and passes every one of its rules.
type Importer struct {
	Accepted []Payment
	Rejected map[string]error // payment ID -> why it was rejected

	rules []Rule
}

// NewImporter returns an Importer that applies rules on top of requiring an ID.
func NewImporter(rules ...Rule) *Importer {
	return &Importer{Rejected: make(map[string]error), rules: rules}
}

// NewNoRefundsImporter returns an Importer that rejects refunds.
func NewNoRefundsImporter() *Importer { return NewImporter(NoRefunds) }

// NewCappedImporter returns an Importer that rejects payments above limitCents.
func NewCappedImporter(limitCents int64) *Importer { return NewImporter(Cap(limitCents)) }

func (im *Importer) validate(p Payment) error {
	if p.ID == "" {
		return errors.New("missing ID")
	}
	for _, r := range im.rules {
		if err := r.Check(p); err != nil {
			return err
		}
	}
	return nil
}

// Import validates each payment, keeps the valid ones and records why the
// others were rejected. It returns how many it accepted.
func (im *Importer) Import(payments []Payment) int {
	n := 0
	for _, p := range payments {
		if err := im.validate(p); err != nil {
			im.Rejected[p.ID] = err
			continue
		}
		im.Accepted = append(im.Accepted, p)
		n++
	}
	return n
}
