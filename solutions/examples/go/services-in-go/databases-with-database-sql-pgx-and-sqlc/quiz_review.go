// Command quiz_review is the review question's repository method.
package main

import (
	"context"
	"database/sql"
)

type Repo struct{ db *sql.DB }

type Invoice struct {
	ID       int64
	Customer string
}

func (r *Repo) Invoices(ctx context.Context, ids []int64) ([]Invoice, error) {
	var out []Invoice
	for _, id := range ids {
		var inv Invoice
		err := r.db.QueryRowContext(ctx,
			"SELECT id, customer FROM invoices WHERE id = $1", id).Scan(&inv.ID, &inv.Customer)
		if err != nil {
			return nil, err
		}
		out = append(out, inv)
	}
	return out, nil
}

func main() {
	_ = (&Repo{}).Invoices
}
