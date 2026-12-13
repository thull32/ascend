package payments

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"
)

// Client calls the payment provider's HTTP API.
type Client struct {
	BaseURL string       // "https://api.payments.example" in production
	HTTP    *http.Client // injected: timeouts, TLS and test servers come from here
}

func (c *Client) Charge(ctx context.Context, customer string, cents int64) (string, error) {
	body, err := json.Marshal(map[string]any{"customer": customer, "amount": cents})
	if err != nil {
		return "", err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.BaseURL+"/v1/charges", bytes.NewReader(body))
	if err != nil {
		return "", err
	}
	resp, err := c.HTTP.Do(req)
	if err != nil {
		return "", fmt.Errorf("charge %s: %w", customer, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusCreated {
		return "", fmt.Errorf("charge %s: %s", customer, resp.Status)
	}
	var out struct {
		ID string `json:"id"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&out); err != nil {
		return "", fmt.Errorf("charge %s: decoding response: %w", customer, err)
	}
	return out.ID, nil
}

// fakeAPI is a fake of the provider: the endpoint the client uses,
// implemented in memory, with the provider's validation and its decline.
type fakeAPI struct {
	mu      sync.Mutex
	charges []string
	delay   time.Duration
}

func (f *fakeAPI) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost || r.URL.Path != "/v1/charges" {
		http.NotFound(w, r)
		return
	}
	if r.Header.Get("Content-Type") != "application/json" {
		http.Error(w, "want application/json", http.StatusUnsupportedMediaType)
		return
	}
	var in struct {
		Customer string `json:"customer"`
		Amount   int64  `json:"amount"`
	}
	if err := json.NewDecoder(r.Body).Decode(&in); err != nil || in.Amount <= 0 {
		http.Error(w, "bad charge", http.StatusBadRequest)
		return
	}
	select {
	case <-time.After(f.delay): // a slow provider
	case <-r.Context().Done(): // the client gave up
		return
	}
	if in.Customer == "cus-declined" {
		http.Error(w, "card declined", http.StatusPaymentRequired)
		return
	}
	f.mu.Lock()
	f.charges = append(f.charges, in.Customer)
	id := fmt.Sprintf("ch_%d", len(f.charges))
	f.mu.Unlock()
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusCreated)
	json.NewEncoder(w).Encode(map[string]string{"id": id})
}

// roundTripFunc lets a function stand in for the HTTP transport.
type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestChargeWithCannedTransport(t *testing.T) {
	canned := roundTripFunc(func(r *http.Request) (*http.Response, error) {
		return &http.Response{
			StatusCode: http.StatusCreated,
			Header:     http.Header{"Content-Type": {"application/json"}},
			Body:       io.NopCloser(strings.NewReader(`{"id":"ch_1"}`)),
		}, nil
	})
	c := &Client{BaseURL: "https://api.payments.example", HTTP: &http.Client{Transport: canned}}
	if id, err := c.Charge(t.Context(), "cus-1", 900); err != nil || id != "ch_1" {
		t.Fatalf("Charge(%q, 900) = %q, %v; want %q, nil", "cus-1", id, err, "ch_1")
	}
}

func TestChargeAgainstFakeAPI(t *testing.T) {
	srv := httptest.NewTestServer(t, &fakeAPI{})
	c := &Client{BaseURL: "https://api.payments.example", HTTP: srv.Client()}
	if id, err := c.Charge(t.Context(), "cus-1", 900); err != nil || id != "ch_1" {
		t.Fatalf("Charge(%q, 900) = %q, %v; want %q, nil", "cus-1", id, err, "ch_1")
	}
}
