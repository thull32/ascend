package store

import "database/sql"

type Row struct {
	ID   int64
	Name string
}

// Rows streams the result of a query to the caller.
func Rows(db *sql.DB, query string) <-chan Row {
	out := make(chan Row)
	go func() {
		defer close(out)
		rows, err := db.Query(query)
		if err != nil {
			return
		}
		defer rows.Close()
		for rows.Next() {
			var r Row
			if rows.Scan(&r.ID, &r.Name) == nil {
				out <- r
			}
		}
	}()
	return out
}
