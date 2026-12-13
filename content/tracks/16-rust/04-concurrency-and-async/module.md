---
slug: concurrency-and-async
title: Concurrency and async
description: Write concurrent and async Rust that is correct by construction, with tasks you can cancel, state you share deliberately, and backpressure instead of unbounded queues.
prerequisites: [rust/traits-and-api-design]
---
Python gives you a global interpreter lock and `asyncio`; you rarely think about data races because the runtime makes most of them impossible, and you pay for it in parallelism. Rust makes them impossible in a different place: at compile time, through two marker traits, with no runtime cost and no lock you did not ask for. That is the famous part. The part people learn in production is everything the compiler does not check: a task that is cancelled half-way through a write, a mutex guard held across an `.await`, a channel with no bound, a blocking call that stalls every other task on the thread.

This module covers both. It starts with threads, because `Send` and `Sync` are easiest to see there, and with the choice between message passing and shared state. Then the async model itself, built on what Rust essentials showed about futures as state machines: what an executor does, which Tokio runtime you are on, how it differs from `asyncio` and from goroutines. Then the lessons that separate async code that demos well from async code that survives: tasks and structured concurrency, cancellation as drop and what it means for a function to be cancel-safe, timeouts and graceful shutdown; shared state in async code and the actor alternative; backpressure, bounded channels and where blocking work goes; and finally the type-level friction of async Rust (async functions in traits, `Send` bounds, `'static`, `Pin`) explained once so that the compiler's messages stop being a wall.

Threads do not exist in the exercise sandbox, so thread examples are shown with real measured output, and the exercises use Tokio on one thread with paused time: cancellation, ordering and deadlock bugs reproduce there deterministically.
