# MiniOS

MiniOS is currently a small Rust foundation for a userspace
process-management and scheduling system. Right now it is just a
`Process` struct and a set of functions that explore how Rust's
ownership model handles process-related data.

Later H230 discussions may extend MiniOS with:

- a linked ready queue
- real child processes
- scheduling (FIFO, Round Robin, ...)
- concurrency and synchronization (threads, mutexes, channels)
- a TCP client-server interface

**None of those components are implemented yet.** This repository is
Topic 1 only.

## Topic 1

Topic 1 explores Rust ownership and memory semantics using
process-oriented examples ([src/main.rs](src/main.rs)).

### `String`

A `String` owns heap-allocated data (a pointer, length, and capacity
live on the stack; the character bytes live on the heap). Passing a
`String` by value, as `load_process` does, moves ownership into the
function. After the move, the original variable can no longer be used
unless ownership is returned, as `inspect_and_return` does.

### `i32`

`i32` implements the `Copy` trait. Passing it by value, as
`inspect_capacity` does, copies the small fixed-size value onto the
function's stack frame, so the caller's original `i32` remains usable
afterward. This is the key difference from `String`: `Copy` types
never "move away" from their owner.

### Borrowing

`&String` (used by `inspect_process`) allows temporary read-only
access to a `String` without taking ownership of it. `&mut String`
(used by `rename_process`) allows temporary mutable access. Rust's
borrow checker ensures a value can't be read and written at the same
time through conflicting references, which is what prevents whole
classes of memory bugs at compile time.

### Clone

`.clone()` creates another owned `String` with its own heap
allocation, duplicating the contents. This is different from
borrowing: a borrow never copies the heap data, it just grants
temporary access to the existing allocation.

### Slices

`&name[..3]` creates a `&str`, a string slice, referring to part of
the original `String`'s bytes without owning that data. The slice is
only valid as long as the `String` it borrows from is still alive.

## Move Error Experiment

```rust
let name = String::from("compiler");

load_process(name);

println!("{name}");
```

The final line fails to compile because `name` was moved into
`load_process` on the line before it. Once a `String` is moved, the
original binding is no longer valid.

Running `cargo check` on this exact snippet produces:

```
error[E0382]: borrow of moved value: `name`
  --> src/main.rs:10:16
   |
 6 |     let name = String::from("compiler");
   |         ---- move occurs because `name` has type `String`, which does not implement the `Copy` trait
 8 |     load_process(name);
   |                  ---- value moved here
10 |     println!("{name}");
   |                ^^^^ value borrowed here after move
   |
help: consider cloning the value if the performance cost is acceptable
   |
 8 |     load_process(name.clone());
   |                      ++++++++
```

The core message is `borrow of moved value`: the compiler tracks that
`name`'s only owner moved into `load_process`, so any later use of
`name` is rejected. The fix is either to pass a reference
(`&name`) or to `.clone()` the value first.

This project itself never leaves that snippet uncommented — see the
commented-out line in `string_is_moved_into_load_process` in
[src/main.rs](src/main.rs).

## Memory diagram

```text
STACK                         HEAP

name
+------------+
| ptr -------+--------------> c o m p i l e r
| len = 8    |
| cap = 8    |
+------------+

prefix: &str
+------------+
| ptr -------+--------------> c o m
| len = 3    |
+------------+
```

This is conceptual — it illustrates the ownership/borrowing
relationship, not a promise about every low-level implementation
detail.

## Build & test

```bash
cargo fmt
cargo check
cargo test
cargo run
```
