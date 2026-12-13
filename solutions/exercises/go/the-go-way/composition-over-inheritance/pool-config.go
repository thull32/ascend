package exercise

import (
	"errors"
	"fmt"
	"time"
)

// Pool hands out connections to one database.
type Pool struct {
	addr        string
	maxConns    int
	minIdle     int
	dialTimeout time.Duration
	idleTimeout time.Duration
	maxLifetime time.Duration
	appName     string
}

// PoolConfig holds a Pool's optional settings. The zero value of each field
// selects its default.
type PoolConfig struct {
	MaxConns    int           // default 10
	MinIdle     int           // connections kept open when idle; default 0
	DialTimeout time.Duration // default 5s
	IdleTimeout time.Duration // default 5m
	MaxLifetime time.Duration // default 1h
	AppName     string        // reported to the database; default none
}

// NewPool returns a pool for the database at addr.
func NewPool(addr string, cfg PoolConfig) (*Pool, error) {
	if addr == "" {
		return nil, errors.New("pool: empty address")
	}
	p := &Pool{
		addr:        addr,
		maxConns:    10,
		minIdle:     cfg.MinIdle,
		dialTimeout: 5 * time.Second,
		idleTimeout: 5 * time.Minute,
		maxLifetime: time.Hour,
		appName:     cfg.AppName,
	}
	if cfg.MaxConns != 0 {
		p.maxConns = cfg.MaxConns
	}
	if cfg.DialTimeout != 0 {
		p.dialTimeout = cfg.DialTimeout
	}
	if cfg.IdleTimeout != 0 {
		p.idleTimeout = cfg.IdleTimeout
	}
	if cfg.MaxLifetime != 0 {
		p.maxLifetime = cfg.MaxLifetime
	}
	if p.maxConns < 1 || p.minIdle < 0 || p.minIdle > p.maxConns {
		return nil, fmt.Errorf("pool: need 0 <= MinIdle <= MaxConns and MaxConns >= 1, got %d and %d", p.minIdle, p.maxConns)
	}
	return p, nil
}

// The service's pools.

// PrimaryPool serves API requests.
func PrimaryPool() (*Pool, error) {
	return NewPool("db-primary:5432", PoolConfig{MaxConns: 50, MinIdle: 5, AppName: "api"})
}

// ReportsPool serves the nightly reports, which hold connections for minutes.
func ReportsPool() (*Pool, error) {
	return NewPool("db-replica:5432", PoolConfig{MaxConns: 4, IdleTimeout: 30 * time.Minute, AppName: "reports"})
}

// BatchPool serves the import jobs, which run far from the database.
func BatchPool() (*Pool, error) {
	return NewPool("db-primary:5432", PoolConfig{DialTimeout: 30 * time.Second, AppName: "batch"})
}

// LocalPool is for development, with the usual settings.
func LocalPool() (*Pool, error) {
	return NewPool("localhost:5432", PoolConfig{})
}
