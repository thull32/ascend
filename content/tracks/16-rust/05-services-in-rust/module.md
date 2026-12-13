---
slug: services-in-rust
title: "Building services: the Tokio stack"
description: Build an HTTP service on axum, tower, serde, sqlx and tracing the way production Rust teams do, from extractors and middleware to migrations, configuration and tests.
prerequisites: [rust/concurrency-and-async]
---
In Python you pick a framework and it has opinions about everything: routing, validation, the ORM, settings, logging. Rust's service ecosystem is assembled instead of chosen. There is no Django. There is a small set of crates that nearly everyone combines the same way, and the opinions live in how they fit together: axum for routing and extractors, tower for middleware, serde at every boundary, sqlx or an ORM over a connection pool, tracing for logs and spans. Knowing the crates is not the skill. Knowing the seams is: where state lives, where errors turn into responses, where a transaction starts and ends, what runs before the server accepts its first connection.

This module builds one service's worth of those decisions, and reads this platform's own backend as the worked example, since it is an axum service on the same stack. Handlers, extractors, shared state and middleware as tower layers. serde in depth: the attributes you will actually use, enum representations, validating at the boundary, and what borrowed deserialisation buys. Databases: pools, compile-time checked queries against an ORM, transactions, migrations, and the N+1 query in Rust clothing. Typed configuration, secrets, start-up order, health checks and graceful shutdown. Observability with tracing: spans, structured fields, OpenTelemetry, and reporting an error exactly once. And testing: where unit and integration tests live, driving handlers without a socket, fakes over mocks, property and snapshot tests.

Handlers, extractors, serde and error mapping are exercised for real in the sandbox. A real database and a real socket are not available there, so those lessons show measured output from a local Postgres, and the capstone is where you build them.
