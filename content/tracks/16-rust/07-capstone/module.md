---
slug: capstone
title: "Capstone: a job queue in production Rust"
description: Build a durable job queue over HTTP on Postgres, with a worker, on your own machine in five milestones, judged by a conformance suite and reviewed against a reference implementation.
prerequisites: [rust/tooling-and-production]
---
Every exercise in this track ran in a sandbox with one processor and no sockets, files or threads. That was enough to judge ownership in a signature, an error type's design or a cancellation-safe loop. It cannot judge the things a service is made of: a transaction that two workers race for, a process that must drain before it exits, a query that needs a timeout, a binary that has to fit in a small image. The capstone is where those get built, on your machine, with the real toolchain.

You will build `jobq`, a job queue with an HTTP API, Postgres for storage and a worker that claims jobs under a lease. It is small enough to finish in a few weekends and it contains every hard part of a production service: a state machine that must reject invalid transitions, an HTTP contract with precise errors, concurrent claims that must never hand one job to two workers, retries with backoff, graceful shutdown of two binaries, and logs and metrics that someone on call could use. The contract is written down once, in a specification, and a conformance suite checks your implementation against it, so "done" is something you can observe.

The module has six lessons. The first is the brief: the contract, the setup and how the milestones work. Each of the next five guides one milestone: the domain and its errors as types with no I/O; the HTTP API on an in-memory store; the Postgres store; the worker and shutdown; and production readiness, ending with a load test and a profile. Every lesson names the decisions the milestone forces and links the lessons of this track that taught each idiom, then asks you to build before you read on.

A reference implementation is in the repository beside the starter. It is one good answer, written to the standard this track has been teaching, and it is there to be argued with: after each milestone you compare your code with it and decide, difference by difference, which side you would defend in review. The Go track ends in the same service built to the same contract, so if you know both languages you can read the two references side by side and see what each language's idiom does to the same problem.
