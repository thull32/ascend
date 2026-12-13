// Command decode is the request-body decoder the lesson builds: a content
// type check, a size limit, unknown fields rejected, exactly one JSON value,
// and every failure turned into a status and a message a client can act on.
// main sends it a series of bad bodies and prints what each one gets.
package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"net/http/httptest"
	"strings"
)

const maxBodyBytes = 1 << 20

// BadRequest is a client error with a status and a message safe to send back.
type BadRequest struct {
	Status int
	Msg    string
}

func (e *BadRequest) Error() string { return e.Msg }

// decodeJSON decodes exactly one JSON object from r's body into dst.
func decodeJSON(w http.ResponseWriter, r *http.Request, dst any) error {
	if ct := r.Header.Get("Content-Type"); ct != "" {
		mt, _, err := mime.ParseMediaType(ct)
		if err != nil || mt != "application/json" {
			return &BadRequest{http.StatusUnsupportedMediaType, "Content-Type must be application/json"}
		}
	}
	dec := json.NewDecoder(http.MaxBytesReader(w, r.Body, maxBodyBytes))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return decodeError(err)
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return &BadRequest{http.StatusBadRequest, "body must contain a single JSON object"}
	}
	return nil
}

func decodeError(err error) error {
	var syntaxErr *json.SyntaxError
	var typeErr *json.UnmarshalTypeError
	var tooBig *http.MaxBytesError
	switch {
	case errors.As(err, &syntaxErr):
		return &BadRequest{http.StatusBadRequest, fmt.Sprintf("malformed JSON at byte %d", syntaxErr.Offset)}
	case errors.Is(err, io.ErrUnexpectedEOF):
		return &BadRequest{http.StatusBadRequest, "malformed JSON: body ends early"}
	case errors.As(err, &typeErr) && typeErr.Field != "":
		return &BadRequest{http.StatusBadRequest, fmt.Sprintf("field %q must be a JSON %s", typeErr.Field, jsonKind(typeErr.Type.String()))}
	case errors.As(err, &typeErr):
		return &BadRequest{http.StatusBadRequest, "body must be a JSON object"}
	case errors.Is(err, io.EOF):
		return &BadRequest{http.StatusBadRequest, "body must not be empty"}
	case errors.As(err, &tooBig):
		return &BadRequest{http.StatusRequestEntityTooLarge, fmt.Sprintf("body must not be larger than %d bytes", tooBig.Limit)}
	case strings.HasPrefix(err.Error(), "json: unknown field "):
		// encoding/json (v1) has no error type for this one.
		return &BadRequest{http.StatusBadRequest, "unknown field " + strings.TrimPrefix(err.Error(), "json: unknown field ")}
	default:
		return err // not the client's fault: a 500
	}
}

// jsonKind names the JSON type a Go type decodes from, for error messages.
func jsonKind(goType string) string {
	switch {
	case strings.HasPrefix(goType, "int"), strings.HasPrefix(goType, "uint"), strings.HasPrefix(goType, "float"):
		return "number"
	case goType == "string":
		return "string"
	case goType == "bool":
		return "boolean"
	case strings.HasPrefix(goType, "[]"):
		return "array"
	default:
		return "object"
	}
}

type CreateUser struct {
	Name  string `json:"name"`
	Email string `json:"email"`
	Age   int    `json:"age"`
}

func createUser(w http.ResponseWriter, r *http.Request) {
	var req CreateUser
	if err := decodeJSON(w, r, &req); err != nil {
		var bad *BadRequest
		if errors.As(err, &bad) {
			http.Error(w, bad.Msg, bad.Status)
			return
		}
		http.Error(w, "internal error", http.StatusInternalServerError)
		return
	}
	fmt.Fprintf(w, "created %+v\n", req)
}

func main() {
	big := `{"name": "` + strings.Repeat("a", maxBodyBytes) + `"}`
	for _, c := range []struct{ label, ctype, body string }{
		{"valid", "application/json", `{"name": "Ada", "age": 36}`},
		{"trailing value", "application/json", `{"name": "Ada"}{"name": "Bob"}`},
		{"trailing garbage", "application/json", `{"name": "Ada"} xyz`},
		{"unknown field", "application/json", `{"name": "Ada", "admin": true}`},
		{"wrong type", "application/json", `{"age": "36"}`},
		{"not an object", "application/json", `[1, 2]`},
		{"syntax error", "application/json", `{"name": "Ada",}`},
		{"truncated", "application/json", `{"name": `},
		{"empty", "application/json", ``},
		{"too large", "application/json", big},
		{"form post", "application/x-www-form-urlencoded", `name=Ada`},
	} {
		req := httptest.NewRequest("POST", "/users", strings.NewReader(c.body))
		req.Header.Set("Content-Type", c.ctype)
		rec := httptest.NewRecorder()
		createUser(rec, req)
		fmt.Printf("%-17s -> %d %s", c.label, rec.Code, rec.Body.String())
	}
}
