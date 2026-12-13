---
slug: errors-and-types
title: Errors and types that carry meaning
description: Design errors a caller can act on and types that make the wrong program fail to compile, using the conventions the Rust ecosystem settled on.
---
Python reports failure by raising, and any function may raise anything. Rust reports failure in the return type, so every error a function can produce is part of its signature, and the caller's handling of it is checked. That one difference changes how you design a function, a module and a service, and it is where a Python engineer's first Rust goes most visibly wrong: `unwrap()` on everything, `Result<T, String>`, one giant error enum, or a `Box<dyn Error>` passed around because it made the compiler stop complaining.

This module builds the alternative in the order you meet it. First the mechanics of errors as values: `Result`, `Option`, `?`, the `From` conversion behind it, and a policy for `unwrap`, `expect` and panics that a team can hold. Then the two halves of the ecosystem's convention: errors shaped for callers in a library, with `thiserror`, and errors shaped for operators in an application, with `anyhow` and context. Then the boundary where a domain error becomes an HTTP response, read through this app's own `AppError`. The last lesson turns from errors to types in general: enums instead of flags, newtypes, parsing instead of validating, and builders that cannot be misused, so that the states you would have guarded against at run time cannot be written down.
