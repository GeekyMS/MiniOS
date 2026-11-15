# MiniOS experiment log

One entry per milestone: predictions made before running something, the
bug hunt log, and checkpoint answers. See `CLAUDE.md` and the plan for the
process this follows.

## M1 — Topic 1 migration

**Predictions (before the build):**
1. needs to get imported first, or be in the same namespace
2. if they're not public then you won't be able to access that data outside
   that file — like `protected` in Java

**Bug hunt**

- Bugs announced: 1, compile-time, in `src/main.rs`.
- Answer key: `.bughunt/m1.md` (sha256: 1d04f6833adba112dc1ecfb7f1c05e110a28510555839c3dde1360d826c27c7f)

| Bug | Symptom | How narrowed down | Root cause | Hints used |
|---|---|---|---|---|
| 1 | `cargo check` fails: `error[E0432]: unresolved import` at `src/main.rs:5`, on `use crate::ownership::Process;` | First guess was a missing `extern crate` declaration (pre-2018-edition habit); corrected — edition 2024 auto-links a package's own lib crate, no `extern crate` needed. Then tried `use crate::minios::Process;` (mixed `crate::` and the crate name), which still failed for the same underlying reason. | `crate::` always resolves within the *current* crate. `main.rs` is its own binary crate root, separate from the `minios` library crate, so `crate::` there can never reach `ownership` no matter what follows it. Fixing it requires naming the library crate directly. | B1/B2-level nudges (which file, which line), then a conceptual explanation of crate vs. module boundaries |

**Fix:** `use minios::ownership::Process;`

**Checkpoint answers**

1. A package can produce more than one crate: `src/lib.rs` compiles to one library crate (named after `[package] name`, here `minios`), and each of `src/main.rs` / `src/bin/*.rs` compiles to its own separate binary crate with an independent module tree. `crate::` inside a file always means "root of whichever crate this file belongs to" — so it can never reach across from a binary into the library. `main.rs` sees the library only by naming it directly (`minios::...`), the same way it would name any other external dependency; Cargo auto-links a package's own lib crate to its binaries, so no `Cargo.toml` change or `extern crate` was needed (that mechanism predates the 2018 edition).

2. `Process`'s fields and the `ownership` functions were private by default. Once `ownership.rs` became a *separate module* reached from `main.rs` through a crate boundary, `main.rs` could no longer construct a `Process { pid, name }` literal or call functions it couldn't see — private items are only visible within their own module and its descendants. Making the struct, its fields, and the functions `pub` was required for `main.rs`, standing outside that module, to use them at all. Since `main.rs` now actually uses them (via `use minios::ownership::Process;` and the `Process { .. }` literal), the compiler no longer considers them dead code.

## M2 — process table, linked ready queue, simulated manager

**Predictions (before running `cargo run -- demo table`):**
_(write yours here before running it)_

**Bug hunt**

- Bugs announced: 2, one compile-time and one test-failing, both in
  `src/manager.rs`.
- Answer key: `.bughunt/m2.md` (sha256: 27c5eda1040b98a2b840b91358344c45c5544349cc1f53d427c79e13efb26760)

| Bug | Symptom | How narrowed down | Root cause | Hints used |
|---|---|---|---|---|
| | | | | |
| | | | | |

**Checkpoint answers**

1. _(why does Node.next need Box? what would the compiler say without it?)_
2. _(why can't ReadyQueue store &ProcessRecord instead of ProcId? what
   ownership problem would that create with ProcessTable?)_
3. _(walk through remove: at each step, what does `link` borrow, and why
   does the naive `while let Some(node) = cur` version fail?)_
4. _(which invariant would break if Manager::remove removed from the table
   before the queue, even briefly?)_
