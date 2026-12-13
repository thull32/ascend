package exercise

import (
	"errors"
	"fmt"
	"net/http"
)

// ErrNotFound is returned, wrapped, when a document does not exist.
var ErrNotFound = errors.New("not found")

// ConflictError reports an update based on a stale version of a document.
type ConflictError struct {
	Current int // the version the store holds now
}

func (e *ConflictError) Error() string {
	return fmt.Sprintf("version conflict: current version is %d", e.Current)
}

// Doc is a stored document.
type Doc struct {
	Version int
	Body    string
}

// Store keeps documents in memory.
type Store struct {
	docs map[string]Doc
}

// NewStore returns a store holding docs.
func NewStore(docs map[string]Doc) *Store {
	return &Store{docs: docs}
}

func (s *Store) get(id string) (Doc, error) {
	d, ok := s.docs[id]
	if !ok {
		return Doc{}, ErrNotFound
	}
	return d, nil
}

// Read returns the document id. A missing document is an error matching
// ErrNotFound.
func (s *Store) Read(id string) (Doc, error) {
	d, err := s.get(id)
	if err != nil {
		return Doc{}, fmt.Errorf("read document %s: %w", id, err)
	}
	return d, nil
}

// Update replaces the body of id, provided nobody has changed it since
// version base. A stale base is a *ConflictError.
func (s *Store) Update(id string, base int, body string) error {
	d, err := s.get(id)
	if err != nil {
		return fmt.Errorf("update document %s: %w", id, err)
	}
	if d.Version != base {
		return fmt.Errorf("update document %s: %w", id, &ConflictError{Current: d.Version})
	}
	s.docs[id] = Doc{Version: base + 1, Body: body}
	return nil
}

// Status maps an error from Read or Update to an HTTP status and a message
// that is safe to show the client. It looks through any wrapping.
func Status(err error) (int, string) {
	if err == nil {
		return http.StatusOK, "ok"
	}
	if errors.Is(err, ErrNotFound) {
		return http.StatusNotFound, "no such document"
	}
	if c, ok := errors.AsType[*ConflictError](err); ok {
		return http.StatusConflict, fmt.Sprintf("the document has changed: current version is %d", c.Current)
	}
	return http.StatusInternalServerError, "internal error"
}
