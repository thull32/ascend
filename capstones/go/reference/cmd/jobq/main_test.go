package main

import (
	"strings"
	"testing"
	"time"
)

func TestLoadConfig(t *testing.T) {
	const url = "postgres://jobq:hunter2@127.0.0.1:5440/jobq"
	tests := []struct {
		name     string
		vars     map[string]string
		wantErrs []string // variables the error must name; none means valid
	}{
		{name: "minimal", vars: map[string]string{"DATABASE_URL": url}},
		{name: "everything", vars: map[string]string{
			"DATABASE_URL": url, "JOBQ_ADDR": ":0", "JOBQ_LOG_LEVEL": "Debug", "JOBQ_BACKOFF_SCALE_MS": "60000",
			"JOBQ_SHUTDOWN_TIMEOUT_MS": "0", "JOBQ_DB_TIMEOUT_MS": "1",
		}},
		{name: "no database", vars: map[string]string{}, wantErrs: []string{"DATABASE_URL"}},
		{name: "bad database URL", vars: map[string]string{"DATABASE_URL": "postgres://jobq:hunter2@[::1"}, wantErrs: []string{"DATABASE_URL"}},
		{name: "address without port", vars: map[string]string{"DATABASE_URL": url, "JOBQ_ADDR": "localhost"}, wantErrs: []string{"JOBQ_ADDR"}},
		{name: "address with a bad port", vars: map[string]string{"DATABASE_URL": url, "JOBQ_ADDR": "localhost:99999"}, wantErrs: []string{"JOBQ_ADDR"}},
		{name: "several at once", vars: map[string]string{
			"DATABASE_URL": url, "JOBQ_LOG_LEVEL": "loud", "JOBQ_BACKOFF_SCALE_MS": "0", "JOBQ_DB_TIMEOUT_MS": "x",
		}, wantErrs: []string{"JOBQ_LOG_LEVEL", "JOBQ_BACKOFF_SCALE_MS", "JOBQ_DB_TIMEOUT_MS"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			cfg, err := loadConfig(func(k string) string { return tt.vars[k] })
			if len(tt.wantErrs) == 0 {
				if err != nil {
					t.Fatalf("loadConfig() error: %v", err)
				}
				if cfg.db.ConnConfig.ConnectTimeout != cfg.dbTimeout {
					t.Errorf("connect timeout = %v, want the database timeout %v", cfg.db.ConnConfig.ConnectTimeout, cfg.dbTimeout)
				}
				return
			}
			if err == nil {
				t.Fatalf("loadConfig() = nil error, want one naming %v", tt.wantErrs)
			}
			for _, name := range tt.wantErrs {
				if !strings.Contains(err.Error(), name) {
					t.Errorf("error %q does not name %s", err, name)
				}
			}
			if strings.Contains(err.Error(), "hunter2") {
				t.Errorf("error %q prints the database password", err)
			}
		})
	}
}

func TestLoadConfigDefaults(t *testing.T) {
	cfg, err := loadConfig(func(k string) string {
		return map[string]string{"DATABASE_URL": "postgres://localhost/jobq"}[k]
	})
	if err != nil {
		t.Fatal(err)
	}
	if cfg.addr != "127.0.0.1:8080" || cfg.backoffBase != time.Second || cfg.shutdownTimeout != 10*time.Second || cfg.dbTimeout != 5*time.Second {
		t.Errorf("defaults = %+v", cfg)
	}
}
