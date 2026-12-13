---
slug: errors-and-types
title: Errors and types
description: Handle errors as ordinary values with the conventions Go teams rely on, use panics and generics only where they earn their place, and design types that are hard to misuse.
prerequisites: [go/the-go-way]
---
`if err != nil` is the first thing people notice about Go and the first thing they complain about. Coming from Python it looks like exception handling written out by hand, three lines at a time. It is closer to the opposite: errors are ordinary return values, so the unhappy path is as visible in the code as the happy one, and deciding what to do with a failure (wrap it, translate it, handle it, give up) is a decision you make at each call rather than somewhere up the stack. The verbosity is the price; the conventions in this module are what you get for it.

The first lesson is that set of conventions: wrapping with `%w` so the cause survives, `errors.Is` and `errors.As` instead of comparing strings, the three shapes of error (sentinel values, typed errors, opaque errors) and when each is the right API, how to write an error message, and the rule that an error is handled exactly once. Then the other tools for when things go wrong: `defer` and what it costs, `panic` and `recover` and the narrow cases where each is right, and cleaning up resources reliably. Then two lessons on types. Generics, which arrived late and which the community uses sparingly: when a type parameter pays for itself, when an interface is still better, and the generic standard library that replaced a decade of hand-written helpers. And type design: enumerations with `iota`, staying away from `any`, constructors that validate, unexported fields, and struct tags.

This module mirrors the Rust track's module on errors and types, and each lesson says where the two languages reached the same idea by different roads.
