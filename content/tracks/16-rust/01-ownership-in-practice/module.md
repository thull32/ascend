---
slug: ownership-in-practice
title: Ownership as API design
description: Turn ownership from a fight with the borrow checker into a design tool, so that signatures say who owns, who borrows and who may mutate, and clones are a decision.
---
A Python engineer's first Rust is recognisable from across the room: `.clone()` wherever the compiler complained, `String` and `Vec<T>` in every signature, loops over indices, and `Rc<RefCell<_>>` reached for the moment two things need to see the same data. Each of those is a way of making Rust behave like a language with a garbage collector, and each one works. The code is slower than it needs to be, but that is the smaller cost. The larger one is that the types no longer say anything: a function that takes a `String` it only reads has lied to its caller about what it needs.

This module treats ownership as what it is in idiomatic Rust: the vocabulary an API is written in. It starts from the transliterated code and names the shift that replaces it, then works through the decisions in the order a signature forces them on you. What a parameter should borrow and what it should own. Why iterator chains are the default and when a plain loop reads better. What it costs to put a reference in a struct, and the ways out when the data is self-referential or graph-shaped. When shared ownership and interior mutability are the right tool and when they are the `Arc<Mutex<everything>>` smell. The last lesson is the honest one about `clone`: when it is the right answer, how to tell a cheap clone from an expensive one, and how to find the copies you did not mean to make.

Every lesson cites the convention where the community wrote one down (the Rust API Guidelines, clippy's lints, the standard library's own signatures) and measures the cost where the argument is about cost. The exercises compile for real: several start from code that does not compile and ask you to fix it without cloning.
