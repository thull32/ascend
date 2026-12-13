---
slug: performance-and-production
title: Performance and production
description: Run Go in production with a working model of its garbage collector and scheduler, ship small static binaries, and review Go code the way its maintainers do.
prerequisites: [go/testing-and-tooling]
---
Go's performance story is that you mostly do not need one. The runtime is fast enough by default that most services never tune it, which is why the engineers who can are valuable: when a service's memory doubles under a container limit, or its tail latency climbs with the core count, the cause is in the garbage collector's pacing or the scheduler's view of the machine, and neither shows up in the code you wrote.

This module is the operational end of the track. Memory and the garbage collector: escape analysis, what allocates, `GOGC` and `GOMEMLIMIT`, how the collector behaves inside a container, and where `sync.Pool` helps and hurts. The scheduler under load: goroutines, threads and processors when the system is busy, `GOMAXPROCS` and CPU limits, blocking system calls, and where latency tails come from. Shipping: static binaries, cross-compilation, build tags, version stamping, small images, and `go:embed`. It builds on the mechanisms in Go essentials and adds what you do with them when the pager goes off.

The last lesson is the one the whole track has been preparing: reading and reviewing Go. It turns Go Code Review Comments and Google's style decisions into a checklist you can apply to a pull request, and walks through reading a large, unfamiliar Go codebase. After it comes the capstone, where you build a production service of your own and review it against the reference.
