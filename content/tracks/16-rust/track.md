---
slug: rust
title: Rust, Idiomatically
description: Write Rust the way the people who maintain its ecosystem write it, from ownership as API design to a production service on Tokio, with every idiom traced to the mechanism behind it.
icon: code
elective: true
---
You can already program. You may even have shipped some Rust: it compiled, after a fight, with a `clone()` on most lines, a `String` for every error and an `Arc<Mutex<_>>` around anything two functions touched. That code works, and an experienced Rust reviewer would send most of it back. This track is about the distance between Rust that compiles and Rust that its community would write.

It assumes fluency in another language (the examples start from Python) and the mechanics in [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials): ownership, borrowing, traits, enums and the async state machine. It does not teach syntax. Each lesson starts from the habit you bring, shows what it turns into when transliterated, and replaces it with the idiom and the reason the idiom is the natural shape: what the compiler can now check, what the type now promises a caller. Where the community has written the rule down (the Rust API Guidelines, clippy's lints, the standard library's own conventions) the lesson cites it; where the community still argues, the lesson says so and takes a position.

The exercises use the real toolchain. Your file is compiled with rustc and checked by clippy on the server, then run against tests you can read. Some start from code that does not compile and ask you to fix it without reaching for `clone()`; others start from code that passes every test and ask you to make it idiomatic, with the linter as the judge. The quizzes ask you to predict what a program does and to review a diff the way a maintainer would. Threads, sockets and a real database do not fit in a browser exercise, so the track ends in a capstone you build on your own machine: a small production service on Tokio, axum and Postgres.
