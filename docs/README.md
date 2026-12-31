# MiniOS documentation

Start with the [top-level README](../README.md) for what MiniOS is and its
status. This page maps the documentation and sets the conventions it
follows.

## Map

| If you want to… | Read |
|---|---|
| Build MiniOS, boot it in QEMU and run the tests | [Getting started](getting-started.md) |
| Understand how the system fits together | [Architecture](architecture.md) |
| Understand one part in depth | [Subsystems](#subsystems) below |
| Look up a request, a build option or a test suite | [Reference](#reference) below |
| Know what is defended, how, and what is not | [SECURITY.md](../SECURITY.md) |
| Know why something was designed the way it was | [DECISIONS.md](../DECISIONS.md) |
| See the milestones and what is left | [PLAN.md](../PLAN.md) |
| See test results, deliberate breakage and bugs found | [EXPERIMENTS.md](../EXPERIMENTS.md) |

### Subsystems

Each document covers one part of the system and has the same sections
(see [Conventions](#conventions)).

| Document | Covers | Main source |
|---|---|---|
| [Scheduler core](subsystems/scheduler-core.md) | Process table, FIFO / Round Robin / CFS, the executor interface, the Mac drivers | `minios-core/`, `minios-host/` |
| [Boot](subsystems/boot.md) | Pi start-up, the PC's UEFI loader, the handover | `kernel/src/arch/`, `loader/`, `kernel/src/handover.rs` |
| [Memory](subsystems/memory.md) | Frames, kernel heap, page tables, program address spaces, the window, the door | `kernel/src/{frames,heap,paging,space,layout}.rs`, `kernel/src/arch/memory.rs` |
| [Interrupts and time](subsystems/interrupts-and-time.md) | Exception entry, the 10 ms tick, device interrupts, flood handling, crash reports | `kernel/src/interrupts.rs`, `kernel/src/arch/*/`, `kernel/src/board/*/interrupts.rs` |
| [Threads](subsystems/threads.md) | Kernel threads on the scheduler core, stacks, locks | `kernel/src/threads.rs`, `kernel/src/slots.rs`, `kernel/src/arch/lock.rs` |
| [Programs](subsystems/programs.md) | The ELF loader, user mode, requests, starting and ending programs | `kernel/src/{programs,requests,elf}.rs`, `user/runtime/` |
| [Tickets](subsystems/tickets.md) | Capabilities: kinds, passing on, revocation | `kernel/src/tickets.rs` |
| [Messages and files](subsystems/ipc-and-files.md) | Talking points (IPC), the file system program, the FAT32 reader | `kernel/src/talk.rs`, `user/fs/`, `minios-fat/` |
| [Storage](subsystems/storage.md) | Disks, partition tables, the Pi's SD driver, the PC's AHCI driver | `kernel/src/{disk,partition,sd}.rs`, `kernel/src/board/pc/ahci.rs` |
| [IOMMU and DMA](subsystems/iommu.md) | ACPI tables, Intel VT-d, the interrupt filter, the PC's DMA policy | `kernel/src/acpi.rs`, `kernel/src/board/pc/{vtd,pci,storage}.rs` |
| [Console and input](subsystems/console-and-input.md) | Serial ports, the PC screen and font, keyboards | `kernel/src/{console,screen,font,keyboard,keys}.rs` |
| [Shell](subsystems/shell.md) | The shell, its commands, and how it hands out tickets | `user/shell/`, `user/commands/`, `kernel/src/keeper.rs` |

### Reference

| Document | Contents |
|---|---|
| [Requests](reference/requests.md) | Every request a program can make: registers, arguments, ticket, answer, refusals |
| [Build](reference/build.md) | Cargo aliases, features, environment variables, disk images, toolchain |
| [Testing](reference/testing.md) | Each test suite, what it covers, how to run one, known timing flakes |
| [Glossary](reference/glossary.md) | MiniOS's own names and the standard terms they correspond to |

### History

| Document | Contents |
|---|---|
| [Topic 1: ownership notes](history/topic1-ownership.md) | Course notes on Rust ownership from the project's first part |
| [Audit at B9b](history/audit-b9b.md) | An audit of the code as it stood at B9b; its fixes are D125 |

## Conventions

### Where each kind of fact lives

Each fact has one home. Other documents link to it instead of restating
it, so that it cannot drift.

| Fact | Home |
|---|---|
| What is defended, and whether a test attacks it | [SECURITY.md](../SECURITY.md) |
| Why a design was chosen, and what was rejected | [DECISIONS.md](../DECISIONS.md) |
| How a part works: mechanism, invariants, failure modes | The subsystem document |
| Exact interfaces: numbers, limits, layouts | The reference documents |
| Milestones, status, work not yet done | [PLAN.md](../PLAN.md) |
| What a test run or an experiment showed | [EXPERIMENTS.md](../EXPERIMENTS.md) |

Decisions are cited by number (`D66`). Every entry in `DECISIONS.md` is a
heading that starts with its number, so a search for `D66.` finds it.
Attacks are cited by their row in `SECURITY.md` (`A1`, `C2`, `E4c`).

### Kinds of document

Adapted from Fuchsia's documentation types:

- **Concept** (architecture, subsystems): how something works and why.
  Describes the system as it is in the code now.
- **Procedure** (getting started): numbered steps, each one checked by
  running it.
- **Reference**: exact facts, laid out the same way on every entry, and
  checked against the source.

### Subsystem documents

Every subsystem document has these sections, in this order. A section with
nothing to say is left out.

1. **Purpose**: what it is for, in a few sentences.
2. **Source**: the files, as links.
3. **Design**: how it works, with a diagram where one helps.
4. **Invariants**: what must always hold, and what enforces it.
5. **Failure modes**: what happens when something goes wrong.
6. **Security**: links to the rows of `SECURITY.md` it carries.
7. **Tests**: where it is tested.
8. **Limitations**: what it does not do yet, said plainly.
9. **Decisions**: the D-numbers behind it.

### Style

- Present tense, describing what the code does now. Planned work is named
  only in **Limitations** sections and in `PLAN.md`.
- Never state something the code does not do. When something was not
  checked, say so.
- MiniOS uses its own plain names: *ticket*, *request*, *talking point*,
  *the door*, *the window*. The standard term is given where each first
  appears in a document, and in the [glossary](reference/glossary.md).
  The code uses the same names.
- Source files are linked by path from the repository root, written as
  relative links (`../kernel/src/talk.rs` from `docs/`). Name the function
  or type rather than a line number: line numbers drift.
- Diagrams are Mermaid, which GitHub renders.
- Commands are written to be copied as they are, from the repository root.

### Keeping documentation current

- Documentation changes in the same commit as the code it describes.
- A new subsystem gets a document from the template above, and a row in
  the map on this page.
- `SECURITY.md` is checked by a test: every row marked tested must name
  tests that exist (`minios-host/tests/security_doc.rs`, D104). Renaming a
  test means updating its row.
- `DECISIONS.md` and `EXPERIMENTS.md` are logs: entries are added, not
  rewritten. A decision that changes gets a new entry that says what it
  supersedes; a decision is corrected in place only to record how it was
  built.
