---
slug: services-in-go
title: "Building services: the standard library first"
description: Build an HTTP service on net/http, encoding/json, pgx and log/slog the way production Go teams do, wired by hand in main, with timeouts, graceful shutdown and tests.
prerequisites: [go/concurrency]
---
The Python reflex is to choose a framework first. The Go reflex, learned the hard way by teams that chose frameworks early, is to start with the standard library and add a dependency when a specific need shows up. Since Go 1.22 the built-in router matches methods and path wildcards, `log/slog` is a structured logger, and `net/http` is a production-grade server once you set the timeouts it leaves at zero. A senior Go engineer can build a service with almost no third-party code, and knows exactly which gaps are worth filling: a Postgres driver, a query generator, perhaps a router with middleware groups.

This module builds that service one seam at a time. `net/http` done properly: handlers, the pattern syntax, middleware as plain functions, the server timeouts and what each one bounds, graceful shutdown, and when reaching for chi is reasonable. JSON and API design: the traps in `encoding/json` (zero values, `omitempty`, unknown fields, numbers), validating requests, and consistent error responses. Databases: `database/sql` and its pool, contexts and transactions, pgx, why many teams prefer sqlc to an ORM, and migrations. Configuration, logging and observability: flags and environment, `slog`, OpenTelemetry, metrics, and pprof endpoints. And structure: dependencies wired explicitly in `main`, a `run` function you can test, constructors instead of a dependency-injection framework, and interfaces only at the seams that need them.

Handlers, JSON and middleware are exercised for real in the sandbox with `httptest`. A real database and a real listener are not available there, so those lessons show measured output from a local Postgres, and the capstone is where you build them.
