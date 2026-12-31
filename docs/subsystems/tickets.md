# Tickets

## Purpose

A *ticket* is MiniOS's capability: an unforgeable permission to do one
thing. Every request that needs permission names a ticket, and nothing
else grants access: there are no user identities, no access lists and no
global names (D32, D66). A program's tickets come only from the program
that started it, so what a program can reach is decided by its starter,
and is never more than the starter had.

## Source

| File | Contents |
|---|---|
| [`kernel/src/tickets.rs`](../../kernel/src/tickets.rs) | Ticket kinds, the per-program list, passing on and giving up |
| [`kernel/src/programs.rs`](../../kernel/src/programs.rs) | Where each request checks its ticket (`Program::serve` and the functions it calls) |

## Design

### The list

The kernel keeps each program's tickets in a fixed list of 16 entries.
The program names a ticket only by its position, 0 to 15. It never sees
the ticket itself, so it cannot forge, copy or alter one; a number that is
not a ticket it holds is refused with `NoTicket` (D66, D79).

### Kinds

| Kind | Allows | Can be passed on or dropped? |
|---|---|---|
| `Print` | Showing text, tagged with the program's name (`Write`) | yes |
| `Start(n)` | Starting built-in program number *n* (`Start`, `StartWith`, D78) | yes |
| `Child { key, pages }` | Waiting for, checking and stopping one program this one started (D77, D98) | no |
| `Serve(point)` | Receiving and replying on one talking point (D80) | no: a point has one server |
| `Talk { point, badge }` | Sending messages to a talking point; each is stamped with `badge` (D81, D87) | yes |
| `Disk(n)` | Reading blocks of disk *n*: 0 the memory disk, 1 the machine's disk (D84, D89) | yes |
| `Keyboard` | Reading typed keys, and showing untagged text (`ReadKeys`, `Show`, D94) | no |
| `Programs` | Listing running programs, without addresses (`ListPrograms`, D97) | yes |

### Passing tickets on

Tickets move in two ways only:

1. **At start.** `Start` takes a bit mask of the starter's tickets; the
   chosen ones are copied, numbered from 0 in the same order, into the new
   program's list (D74, D75). Child, Serve and Keyboard tickets cannot be
   chosen: the request is refused.
2. **In a reply.** A server can hand a caller a new `Talk` ticket for the
   same point with a badge of its choosing (`Reply` with a badge). This is
   how the file system gives out a ticket for one folder or file (D87).

The kernel hands the first programs their tickets at boot (`demo.rs`).

### Badges

A Talk ticket's badge is chosen by the server, carried by the kernel, and
stamped on every message sent through it. The caller cannot see or change
it. A server can therefore encode what a ticket is for in its badge and
trust it on every message, without keeping any table of its own (D81,
D88). The file system encodes a folder or file in it (see
[Messages and files](ipc-and-files.md)).

### Giving up

`Drop` removes a ticket from the list, freeing its slot. Child, Serve and
Keyboard tickets cannot be dropped, because the kernel still needs them;
a Child ticket is used up by `Wait` or a final `Check`.

## Invariants

- A ticket exists only in a kernel-held list.
- A program's tickets are a subset of what its starter held, plus Child
  tickets for programs it started and Talk tickets servers gave it.
- Exactly one program holds a given Serve ticket, and only the shell holds
  the Keyboard ticket.

## Failure modes

Every misuse is refused and the program goes on (D67): a number that is
not a held ticket or is the wrong kind (`NoTicket`), choosing a ticket that
may not leave (`NoTicket`), a full list (`NoRoom`).

## Security

Attacks C2 (gaining privileges), C3 (confused deputy) and C4 (children
inheriting too much); the B5b section of [SECURITY.md](../../SECURITY.md).
`chains.rs` runs random sequences of ticket operations against a model of
what the program should hold (D102).

## Tests

`tickets` unit tests; the hostile programs suite, including `chains`,
`fs_attacks`, `block_attacks`, `shell_attacks` and `stranded`.

## Limitations

- 16 tickets per program.
- No revocation of a ticket already passed on, other than ending the
  program that holds it.
- Talking points are created only by the kernel (D88).

## Decisions

D32, D66, D73 to D79, D81, D87, D94, D97.
