// Command sqlc_orders is the code sqlc v1.31.1 generated from the lesson's
// query.sql (db.go, models.go and query.sql.go, joined into one file and
// moved to package main), plus a main that calls it.
package main

import (
	"context"
	"fmt"
	"os"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
)

// ---- generated: db.go ----

type DBTX interface {
	Exec(context.Context, string, ...interface{}) (pgconn.CommandTag, error)
	Query(context.Context, string, ...interface{}) (pgx.Rows, error)
	QueryRow(context.Context, string, ...interface{}) pgx.Row
}

func New(db DBTX) *Queries {
	return &Queries{db: db}
}

type Queries struct {
	db DBTX
}

func (q *Queries) WithTx(tx pgx.Tx) *Queries {
	return &Queries{
		db: tx,
	}
}

// ---- generated: models.go ----

type Order struct {
	ID         int64
	CustomerID int64
	TotalCents int64
	Note       pgtype.Text
	CreatedAt  pgtype.Timestamptz
}

type OrderItem struct {
	ID      int64
	OrderID int64
	Sku     string
	Qty     int32
}

// ---- generated: query.sql.go ----

const createOrder = `-- name: CreateOrder :one
INSERT INTO orders (customer_id, total_cents, note)
VALUES ($1, $2, $3)
RETURNING id, customer_id, total_cents, note, created_at
`

type CreateOrderParams struct {
	CustomerID int64
	TotalCents int64
	Note       pgtype.Text
}

func (q *Queries) CreateOrder(ctx context.Context, arg CreateOrderParams) (Order, error) {
	row := q.db.QueryRow(ctx, createOrder, arg.CustomerID, arg.TotalCents, arg.Note)
	var i Order
	err := row.Scan(
		&i.ID,
		&i.CustomerID,
		&i.TotalCents,
		&i.Note,
		&i.CreatedAt,
	)
	return i, err
}

const getOrder = `-- name: GetOrder :one
SELECT id, customer_id, total_cents, note, created_at FROM orders WHERE id = $1
`

func (q *Queries) GetOrder(ctx context.Context, id int64) (Order, error) {
	row := q.db.QueryRow(ctx, getOrder, id)
	var i Order
	err := row.Scan(
		&i.ID,
		&i.CustomerID,
		&i.TotalCents,
		&i.Note,
		&i.CreatedAt,
	)
	return i, err
}

const itemsForOrders = `-- name: ItemsForOrders :many
SELECT order_id, sku, qty FROM order_items
WHERE order_id = ANY($1::bigint[])
ORDER BY order_id, id
`

type ItemsForOrdersRow struct {
	OrderID int64
	Sku     string
	Qty     int32
}

func (q *Queries) ItemsForOrders(ctx context.Context, orderIds []int64) ([]ItemsForOrdersRow, error) {
	rows, err := q.db.Query(ctx, itemsForOrders, orderIds)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var items []ItemsForOrdersRow
	for rows.Next() {
		var i ItemsForOrdersRow
		if err := rows.Scan(&i.OrderID, &i.Sku, &i.Qty); err != nil {
			return nil, err
		}
		items = append(items, i)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return items, nil
}

const listOrders = `-- name: ListOrders :many
SELECT id, customer_id, total_cents, note, created_at FROM orders
WHERE customer_id = $1
ORDER BY id
`

func (q *Queries) ListOrders(ctx context.Context, customerID int64) ([]Order, error) {
	rows, err := q.db.Query(ctx, listOrders, customerID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var items []Order
	for rows.Next() {
		var i Order
		if err := rows.Scan(
			&i.ID,
			&i.CustomerID,
			&i.TotalCents,
			&i.Note,
			&i.CreatedAt,
		); err != nil {
			return nil, err
		}
		items = append(items, i)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return items, nil
}

const setNote = `-- name: SetNote :execrows
UPDATE orders SET note = $1 WHERE id = $2
`

type SetNoteParams struct {
	Note pgtype.Text
	ID   int64
}

func (q *Queries) SetNote(ctx context.Context, arg SetNoteParams) (int64, error) {
	result, err := q.db.Exec(ctx, setNote, arg.Note, arg.ID)
	if err != nil {
		return 0, err
	}
	return result.RowsAffected(), nil
}

// ---- the application ----

func dsn() string {
	if s := os.Getenv("DATABASE_URL"); s != "" {
		return s
	}
	return "postgres://ascend:ascend@localhost:5433/lesson_go_db"
}

func main() {
	ctx := context.Background()
	pool, err := pgxpool.New(ctx, dsn())
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer pool.Close()

	q := New(pool)
	orders, err := q.ListOrders(ctx, 7)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	ids := make([]int64, len(orders))
	for i, o := range orders {
		ids[i] = o.ID
	}
	items, err := q.ItemsForOrders(ctx, ids)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	fmt.Printf("%d orders, %d items; order %d note valid=%v %q\n",
		len(orders), len(items), orders[9].ID, orders[9].Note.Valid, orders[9].Note.String)

	tx, err := pool.Begin(ctx)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	defer tx.Rollback(ctx)
	n, err := q.WithTx(tx).SetNote(ctx, SetNoteParams{ID: orders[0].ID, Note: pgtype.Text{String: "gift", Valid: true}})
	fmt.Println("rows updated inside a transaction that is never committed:", n, err)
}
