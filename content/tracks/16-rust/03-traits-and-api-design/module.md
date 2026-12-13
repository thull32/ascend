---
slug: traits-and-api-design
title: Traits and API design
description: Design Rust APIs the way widely used crates do, choosing between generics and trait objects, implementing the standard traits callers expect, and keeping a public surface you can evolve.
prerequisites: [rust/errors-and-types]
---
Python's interfaces are conventions: if it has a `read` method, it is file-like. Rust's are traits, checked by the compiler, and the choices you make about them are visible to every caller forever. Whether a function is generic or takes a trait object decides its compile time, its binary size and what callers can pass. Whether your type implements `Debug`, `Clone`, `Eq`, `Hash`, `Default` and `From` decides whether it can be logged, put in a map, tested with `assert_eq!` or converted with `?`. Whether a field is public decides what you can change next year without a major version.

This module is the one that turns a Rust programmer into someone whose crates are pleasant to depend on. It begins with the mechanics that the decisions rest on: static and dynamic dispatch, what monomorphisation costs, where `impl Trait` fits, and which traits can become trait objects. Then the standard traits as a contract with the ecosystem, and a policy for which to derive. Then the Rust API Guidelines used the way maintainers use them, as a review checklist: naming, conversions, constructors and builders, `#[must_use]`, sealed traits. Then the module system as the tool for a small public surface: visibility, re-exports, features, and what counts as a breaking change. The last two lessons cover closures and the function traits, and macros from the consumer's side: what they cost, and why generics come first.

The exercises ask for designs the compiler and clippy can judge: a signature that accepts what callers actually have, a type with the trait implementations its tests rely on, a public API that survives the change the next exercise makes.
