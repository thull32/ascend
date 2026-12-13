---
slug: concurrency
title: Concurrency the Go way
description: Start goroutines you can stop, pass cancellation through every call, bound your parallelism, and know when a mutex is the better tool, the way production Go does it.
---
Starting a goroutine costs one keyword, and that is the trap. In Python you reach for concurrency rarely and deliberately; in Go it is the default, and the hard part is everything after `go`: who waits for the goroutine, how it learns it should stop, what happens to its error, and what bounds how many of them exist. Code that does not answer those questions passes its tests and leaks in production, a few kilobytes at a time, until an instance runs out of memory three weeks later.

This module is organised around those questions. It starts with ownership: every goroutine has an owner and a way to stop, and you can say who closes each channel. Then the tools in the order the conventions build on each other: channels and `select`, `context` as the one cancellation signal every call accepts, and `errgroup` as the standard shape for "do these things concurrently, stop on the first failure, at most n at a time". Then the other half of the story, which the proverb about sharing memory tends to hide: when a mutex or an atomic is the simpler and faster answer, and what the race detector does and does not find. The last lesson is about running it: timeouts everywhere, backpressure, graceful shutdown, and reading a goroutine dump from a service that has stopped responding.
