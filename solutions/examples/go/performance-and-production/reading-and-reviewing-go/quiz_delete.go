// Package users holds the code of a quiz question: a handler under review.
package users

import (
	"context"
	"net/http"
)

type userStore interface {
	Delete(ctx context.Context, id string) error
}

type auditLog interface {
	Record(id, event string) error
}

// Handler serves the users API.
type Handler struct {
	Users userStore
	Audit auditLog
}

func (h *Handler) Delete(w http.ResponseWriter, r *http.Request) {
	userId := r.PathValue("id")
	if err := h.Users.Delete(r.Context(), userId); err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	}
	go h.Audit.Record(userId, "deleted")
	w.WriteHeader(http.StatusNoContent)
}
