package payments

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"testing/synctest"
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
	req.Header.Set("Content-Type", "application/json")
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

func TestChargeOverLoopback(t *testing.T) {
	srv := httptest.NewServer(&fakeAPI{})
	defer srv.Close()
	c := &Client{BaseURL: srv.URL, HTTP: srv.Client()}

	id, err := c.Charge(t.Context(), "cus-1", 900)
	if err != nil || id != "ch_1" {
		t.Fatalf("Charge(%q, 900) = %q, %v; want %q, nil", "cus-1", id, err, "ch_1")
	}
	t.Logf("charged over %s", srv.URL)
	if _, err := c.Charge(t.Context(), "cus-declined", 900); err == nil {
		t.Errorf("Charge(%q, 900) succeeded; want the decline", "cus-declined")
	} else {
		t.Logf("declined: %v", err)
	}
}

func TestChargeInMemory(t *testing.T) {
	srv := httptest.NewTestServer(t, &fakeAPI{})
	c := &Client{BaseURL: "https://api.payments.example", HTTP: srv.Client()}

	id, err := c.Charge(t.Context(), "cus-1", 900)
	if err != nil || id != "ch_1" {
		t.Fatalf("Charge(%q, 900) = %q, %v; want %q, nil", "cus-1", id, err, "ch_1")
	}
}

func TestChargeGivesUpAtTheClientTimeout(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		srv := httptest.NewTestServer(t, &fakeAPI{delay: time.Minute})
		hc := srv.Client()
		hc.Timeout = 5 * time.Second
		c := &Client{BaseURL: "https://api.payments.example", HTTP: hc}

		start := time.Now()
		_, err := c.Charge(t.Context(), "cus-1", 900)
		if took := time.Since(start); err == nil || took != 5*time.Second {
			t.Errorf("Charge against a stalled provider: err = %v after %v; want an error after 5s", err, took)
		}
		t.Logf("%v after %v", err, time.Since(start))
	})
}
