// Command habit is the lesson's opening: an orders service configured and
// observed the way a Python service is, transliterated. It compiles and runs.
package main

import (
	"context"
	"database/sql"
	"log"
	"net/http"
	_ "net/http/pprof" // "for debugging"
	"os"
	"strconv"
	"time"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/prometheus/client_golang/prometheus/promauto"
	"github.com/prometheus/client_golang/prometheus/promhttp"
)

var db *sql.DB

var requests = promauto.NewCounterVec(prometheus.CounterOpts{
	Name: "requests",
}, []string{"path"})

func getOrder(w http.ResponseWriter, r *http.Request) {
	requests.WithLabelValues(r.URL.Path).Inc()
	ms, _ := strconv.Atoi(os.Getenv("DB_TIMEOUT_MS"))
	ctx, cancel := context.WithTimeout(r.Context(), time.Duration(ms)*time.Millisecond)
	defer cancel()
	log.Printf("loading order %s for %s from %s", r.PathValue("id"), r.Header.Get("X-User"), os.Getenv("DATABASE_URL"))
	var status string
	err := db.QueryRowContext(ctx, "SELECT status FROM orders WHERE id = $1", r.PathValue("id")).Scan(&status)
	if err != nil {
		log.Printf("error: %v", err)
		http.Error(w, "internal error", http.StatusInternalServerError)
		return
	}
	w.Write([]byte(status))
}

func main() {
	var err error
	db, err = sql.Open("pgx", os.Getenv("DATABASE_URL"))
	if err != nil {
		log.Fatal(err)
	}
	http.HandleFunc("GET /orders/{id}", getOrder)
	http.Handle("GET /metrics", promhttp.Handler())
	log.Fatal(http.ListenAndServe(":"+os.Getenv("PORT"), nil))
}
