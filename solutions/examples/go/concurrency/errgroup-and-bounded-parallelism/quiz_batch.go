package main

import (
	"context"
	"encoding/json"
	"net/http"

	"golang.org/x/sync/errgroup"
)

type Item struct{ ID string }

type Store interface {
	Get(ctx context.Context, id string) (Item, error)
}

type Server struct{ store Store }

func (s *Server) handleBatch(w http.ResponseWriter, r *http.Request) {
	var req struct{ IDs []string }
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, "bad request", http.StatusBadRequest)
		return
	}
	g, ctx := errgroup.WithContext(r.Context())
	items := make([]Item, len(req.IDs))
	for i, id := range req.IDs {
		g.Go(func() error {
			var err error
			items[i], err = s.store.Get(ctx, id)
			return err
		})
	}
	if err := g.Wait(); err != nil {
		http.Error(w, "lookup failed", http.StatusBadGateway)
		return
	}
	json.NewEncoder(w).Encode(items)
}

func main() {
	http.HandleFunc("POST /batch", (&Server{}).handleBatch)
}
