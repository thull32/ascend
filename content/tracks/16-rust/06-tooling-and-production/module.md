---
slug: tooling-and-production
title: Tooling, performance and production
description: Run a Rust codebase like a maintainer, with a workspace that builds fast, lints that hold a standard, profiles that find the real cost, unsafe kept behind safe interfaces, and binaries that ship small.
prerequisites: [rust/services-in-rust]
---
Rust's tooling is part of the language's culture in a way Python's never quite became. Everyone formats with rustfmt, so nobody argues about style. Clippy carries a great deal of community judgement, and deciding which of its lints your team turns on is a design decision. Cargo's features, workspaces and profiles decide how long your build takes and what ends up in the binary. A senior Rust engineer is expected to have opinions on all of it, and to be able to defend them with a measurement.

This module is about running a Rust codebase over years. Workspaces and features: layout, how feature unification surprises people, where build time goes, lockfiles, the minimum supported Rust version, auditing dependencies. Lints and CI: lint levels and configuration, the warnings-are-errors policy and where it belongs, which pedantic lints teams adopt, doc tests, and a pipeline you can copy. Performance: release profiles, where allocations hide, benchmarks that mean something, flamegraphs, and the discipline of measuring before changing anything. Unsafe and FFI: what `unsafe` actually permits, what soundness means, how the ecosystem documents and tests unsafe code, and the rule that it stays behind a safe interface. And shipping: static linking, container images, cross-compilation, the panic strategy, binary size.

Most of this cannot run in a browser sandbox, so the lessons work from real output on a real machine and give you exact commands to repeat locally; the exercises cover the parts that can be judged by a compiler and a linter.
