// Command before is the orders service as a Python engineer first writes it in
// Go: configuration and connections set up in init, dependencies in package
// variables, handlers that reach for them, and a helpers package (inlined
// here, marked "package utils", so the file stands alone).
package main

import (
	"context"
	"database/sql"
	"encoding/json"
	"log"
	"log/slog"
	"net/http"
	"os"
	"strconv"
	"time"

	_ "github.com/jackc/pgx/v5/stdlib"
)

// ---- package utils ----

func GetEnv(key, fallback string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return fallback
}

func WriteJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(v)
}

func Must(err error) {
	if err != nil {
		log.Fatal(err)
	}
}

// ---- package main ----

var (
	db          *sql.DB
	logger      *slog.Logger
	addr        string
	expireAfter time.Duration
)

func init() {
	logger = slog.New(slog.NewJSONHandler(os.Stdout, nil))
	addr = GetEnv("ADDR", ":8080")
	expireAfter, _ = time.ParseDuration(GetEnv("EXPIRE_AFTER", "30m"))
	var err error
	db, err = sql.Open("pgx", os.Getenv("DATABASE_URL"))
	Must(err)
}

type Order struct {
	ID       int64     `json:"id"`
	Customer string    `json:"customer"`
	Cents    int       `json:"cents"`
	Status   string    `json:"status"`
	Created  time.Time `json:"created"`
}

func createOrder(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Customer string `json:"customer"`
		Cents    int    `json:"cents"`
	}
	if err := json.NewDecoder(r.Body).Decode(&in); err != nil || in.Customer == "" || in.Cents <= 0 {
		WriteJSON(w, http.StatusBadRequest, map[string]string{"error": "want a customer and a positive amount"})
		return
	}
	o := Order{Customer: in.Customer, Cents: in.Cents, Status: "pending"}
	err := db.QueryRowContext(r.Context(),
		`INSERT INTO orders (customer, cents, status) VALUES ($1, $2, $3) RETURNING id, created`,
		o.Customer, o.Cents, o.Status).Scan(&o.ID, &o.Created)
	if err != nil {
		logger.Error("create order", "err", err)
		WriteJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal error"})
		return
	}
	WriteJSON(w, http.StatusCreated, o)
}

func getOrder(w http.ResponseWriter, r *http.Request) {
	id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
	if err != nil {
		WriteJSON(w, http.StatusNotFound, map[string]string{"error": "no such order"})
		return
	}
	var o Order
	err = db.QueryRowContext(r.Context(),
		`SELECT id, customer, cents, status, created FROM orders WHERE id = $1`, id).
		Scan(&o.ID, &o.Customer, &o.Cents, &o.Status, &o.Created)
	if err == sql.ErrNoRows {
		WriteJSON(w, http.StatusNotFound, map[string]string{"error": "no such order"})
		return
	}
	if err != nil {
		logger.Error("get order", "err", err)
		WriteJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal error"})
		return
	}
	WriteJSON(w, http.StatusOK, o)
}

// expirePending cancels orders that were never paid. It runs forever.
func expirePending() {
	for range time.Tick(time.Minute) {
		res, err := db.ExecContext(context.Background(),
			`UPDATE orders SET status = 'expired' WHERE status = 'pending' AND created < $1`,
			time.Now().Add(-expireAfter))
		if err != nil {
			logger.Error("expire orders", "err", err)
			continue
		}
		n, _ := res.RowsAffected()
		logger.Info("expired orders", "count", n)
	}
}

func main() {
	http.HandleFunc("POST /orders", createOrder)
	http.HandleFunc("GET /orders/{id}", getOrder)
	go expirePending()
	logger.Info("listening", "addr", addr)
	log.Fatal(http.ListenAndServe(addr, nil))
}
