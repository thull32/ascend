package main

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
)

// Celsius is a float64 with a unit and a way to print itself.
type Celsius float64

func (c Celsius) String() string { return fmt.Sprintf("%.1f°C", float64(c)) }

// Tags is a slice type with the one query its callers need.
type Tags []string

func (t Tags) Has(tag string) bool {
	for _, x := range t {
		if strings.EqualFold(x, tag) {
			return true
		}
	}
	return false
}

func health(w http.ResponseWriter, r *http.Request) {
	fmt.Fprintln(w, "ok")
}

func main() {
	fmt.Println(Celsius(21.456), Tags{"prod", "EU"}.Has("eu"))

	var h http.Handler = http.HandlerFunc(health) // a conversion, not a call
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest("GET", "/healthz", nil))
	fmt.Print(rec.Body.String())
}
