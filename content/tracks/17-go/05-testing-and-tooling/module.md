---
slug: testing-and-tooling
title: Testing and tooling
description: Test Go the way the standard library does, with table-driven tests, fakes, fuzzing and benchmarks, and hold a codebase to a standard with vet, staticcheck and a CI pipeline.
prerequisites: [go/services-in-go]
---
Go ships its testing framework, its formatter, its race detector, its fuzzer, its profiler and its benchmark runner in the box, and the community's habits grew around them. There is a recognisable Go test: a table of cases, a loop, subtests named for the case, a failure message that says what was got and what was wanted. There is a recognisable argument, too, about assertion libraries, and a senior engineer should know both sides of it and why Google's style guide lands where it does.

This module covers how Go code is kept correct. Table-driven tests and the idioms around them: subtests, `t.Helper`, `t.Cleanup`, comparing with `cmp.Diff`, golden files, and the assertion-library question answered honestly. Testing code that has dependencies: fakes over mocks, `httptest`, controlling time, and containers for integration tests against real services. The measuring tools: fuzzing, benchmarks compared properly with `benchstat`, CPU and heap profiles, and the execution tracer. And the tooling that holds a standard without a human in the loop: `gofmt` and `goimports`, `go vet`, staticcheck, golangci-lint, `govulncheck`, module hygiene, and a CI recipe you can copy.

Tests are code you write, so several exercises here turn the usual direction around: you are given an implementation and asked to write the cases that catch its bugs, and the grader runs your cases against broken versions.
