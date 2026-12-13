package exercise

import (
	"context"
	"database/sql"
	"fmt"
)

type Item struct {
	SKU string
	Qty int
}

type Order struct {
	ID         int64
	TotalCents int64
	Items      []Item
}

// The queries the orders database answers. QueryItemsForOrders takes a
// []int64 of order ids as its one argument.
const (
	QueryOrders         = "SELECT id, total_cents FROM orders WHERE customer_id = $1 ORDER BY id"
	QueryItemsForOrder  = "SELECT order_id, sku, qty FROM order_items WHERE order_id = $1 ORDER BY id"
	QueryItemsForOrders = "SELECT order_id, sku, qty FROM order_items WHERE order_id = ANY($1) ORDER BY order_id, id"
)

// OrdersWithItems returns a customer's orders in id order, each with its
// items.
func OrdersWithItems(ctx context.Context, db *sql.DB, customerID int64) ([]Order, error) {
	orders, err := ordersOf(ctx, db, customerID)
	if err != nil || len(orders) == 0 {
		return orders, err
	}
	ids := make([]int64, len(orders))
	index := make(map[int64]int, len(orders))
	for i, o := range orders {
		ids[i], index[o.ID] = o.ID, i
	}
	rows, err := db.QueryContext(ctx, QueryItemsForOrders, ids)
	if err != nil {
		return nil, fmt.Errorf("query items: %w", err)
	}
	defer rows.Close()
	for rows.Next() {
		var orderID int64
		var it Item
		if err := rows.Scan(&orderID, &it.SKU, &it.Qty); err != nil {
			return nil, fmt.Errorf("scan item: %w", err)
		}
		o := &orders[index[orderID]]
		o.Items = append(o.Items, it)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("read items: %w", err)
	}
	return orders, nil
}

func ordersOf(ctx context.Context, db *sql.DB, customerID int64) ([]Order, error) {
	rows, err := db.QueryContext(ctx, QueryOrders, customerID)
	if err != nil {
		return nil, fmt.Errorf("query orders: %w", err)
	}
	defer rows.Close()
	var orders []Order
	for rows.Next() {
		var o Order
		if err := rows.Scan(&o.ID, &o.TotalCents); err != nil {
			return nil, fmt.Errorf("scan order: %w", err)
		}
		orders = append(orders, o)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("read orders: %w", err)
	}
	return orders, nil
}
