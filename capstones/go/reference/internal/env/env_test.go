package env_test

import (
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"example.com/jobq/internal/env"
)

type config struct {
	URL     string
	Addr    string
	Workers int
	Poll    time.Duration
	Level   slog.Level
}

func read(vars map[string]string) (config, error) {
	e := env.New(func(name string) string { return vars[name] })
	c := config{
		URL:     e.Required("URL"),
		Addr:    e.String("ADDR", "127.0.0.1:8080"),
		Workers: e.Int("WORKERS", 4, 1, 100),
		Poll:    e.Millis("POLL_MS", 200, 10, 60000),
		Level:   e.LogLevel("LOG_LEVEL"),
	}
	return c, e.Err()
}

func TestReader(t *testing.T) {
	tests := []struct {
		name string
		vars map[string]string
		want config
	}{
		{
			name: "defaults",
			vars: map[string]string{"URL": "http://q"},
			want: config{URL: "http://q", Addr: "127.0.0.1:8080", Workers: 4, Poll: 200 * time.Millisecond},
		},
		{
			name: "set",
			vars: map[string]string{"URL": "http://q", "ADDR": ":9", "WORKERS": "100", "POLL_MS": "10", "LOG_LEVEL": "DEBUG"},
			want: config{URL: "http://q", Addr: ":9", Workers: 100, Poll: 10 * time.Millisecond, Level: slog.LevelDebug},
		},
		{
			name: "empty is unset",
			vars: map[string]string{"URL": "http://q", "WORKERS": "", "LOG_LEVEL": ""},
			want: config{URL: "http://q", Addr: "127.0.0.1:8080", Workers: 4, Poll: 200 * time.Millisecond},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := read(tt.vars)
			if err != nil {
				t.Fatalf("read(%v) error: %v", tt.vars, err)
			}
			if diff := cmp.Diff(tt.want, got); diff != "" {
				t.Errorf("read(%v) mismatch (-want +got):\n%s", tt.vars, diff)
			}
		})
	}
}

func TestReaderErrors(t *testing.T) {
	tests := []struct {
		name      string
		vars      map[string]string
		wantNames []string // every variable the error must name
	}{
		{name: "missing required", vars: map[string]string{}, wantNames: []string{"URL"}},
		{name: "not a number", vars: map[string]string{"URL": "u", "WORKERS": "four"}, wantNames: []string{"WORKERS"}},
		{name: "below range", vars: map[string]string{"URL": "u", "WORKERS": "0"}, wantNames: []string{"WORKERS"}},
		{name: "above range", vars: map[string]string{"URL": "u", "POLL_MS": "60001"}, wantNames: []string{"POLL_MS"}},
		{name: "bad level", vars: map[string]string{"URL": "u", "LOG_LEVEL": "loud"}, wantNames: []string{"LOG_LEVEL"}},
		{
			name:      "all reported at once",
			vars:      map[string]string{"WORKERS": "-1", "POLL_MS": "x", "LOG_LEVEL": "info+2"},
			wantNames: []string{"URL", "WORKERS", "POLL_MS", "LOG_LEVEL"},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			_, err := read(tt.vars)
			if err == nil {
				t.Fatalf("read(%v) = nil error, want one naming %v", tt.vars, tt.wantNames)
			}
			for _, name := range tt.wantNames {
				if !strings.Contains(err.Error(), name+":") {
					t.Errorf("read(%v) error %q does not name %s", tt.vars, err, name)
				}
			}
		})
	}
}
