# Messages and files

## Purpose

Programs talk by sending a message to a *talking point* (an IPC endpoint)
and waiting for the answer (D80). The file system is the main user: it is
an ordinary program that parses the disk and answers requests to open,
read and list files, so a booby-trapped disk can crash only that program
(D33). Folder access is confined by tickets: a ticket for one folder
reaches nothing outside it.

## Source

| File | Contents |
|---|---|
| [`kernel/src/talk.rs`](../../kernel/src/talk.rs) | Talking points: queues, waiting callers, answers |
| [`kernel/src/programs.rs`](../../kernel/src/programs.rs) | `call`, `receive`, `reply` |
| [`user/fs/src/main.rs`](../../user/fs/src/main.rs) | The file system program |
| [`user/runtime/src/fs.rs`](../../user/runtime/src/fs.rs) | The file protocol, shared by the file system and its clients |
| [`minios-fat/src/lib.rs`](../../minios-fat/src/lib.rs) | The read-only FAT32 reader |

## Design

### Talking points

```mermaid
sequenceDiagram
    participant C as caller
    participant K as kernel
    participant S as server
    S->>K: Receive (Serve ticket): waits
    C->>K: Call (Talk ticket, badge B): message copied in
    K->>S: message copied out, answer = (length, B)
    Note over C: waits, at most its timeout
    S->>K: Reply (maybe with a new badge B')
    K->>C: answer copied in; new Talk ticket (badge B') if given
```

- **Synchronous, copy-based.** The caller blocks until the answer, a
  timeout it chose, or the server's end. Messages are at most 1024 bytes
  each way and are copied by each side's own kernel thread; programs never
  share memory (D80, D88).
- **One server per point.** Only the kernel creates points (at most 16),
  and only one program holds a point's Serve ticket.
- **Bounded waiting.** A caller chooses how long it waits (D106). Each call
  has a sequence number, so an answer that arrives too late is never taken
  for the answer to a later call. A server that receives a new message
  without answering the last refuses the old caller with `NoServer`; a
  server that ends refuses everyone waiting on its point (D86). Because
  `Call` blocks, each caller has at most one message queued, so the queues
  are bounded by the number of threads.
- **No answer from the kernel on the server's behalf.** The kernel checks
  sizes, tickets and addresses; it never interprets message contents.

### The file system program

One copy runs per disk (D89), each holding a Serve ticket and a Disk
ticket. Programs get a Talk ticket for it with badge 0, meaning the whole
disk.

**Protocol** (`user/runtime/src/fs.rs`): a request is one byte, then its
arguments; an answer is one status byte, then the result.

| Request | Through | Arguments | Answer |
|---|---|---|---|
| `OPEN` (1) | folder ticket | path | folder?, size (u32), and a new ticket for it |
| `READ` (2) | file ticket | offset (u32), count (u16, at most 512) | the bytes |
| `LIST` (3) | folder ticket | index (u32) | folder?, size, name; `NOT_FOUND` past the last |

Statuses: `OK` 0, `BAD_REQUEST` 1, `NOT_FOUND` 2, `BAD_PATH` 3,
`NOT_A_FOLDER` 4, `NOT_A_FILE` 5, `BROKEN_DISK` 6. Clients wait at most
5 s for an answer.

**Tickets as badges.** The file system keeps no table of who opened what.
Every ticket it hands out carries the folder or file in its badge, which
the kernel stamps on each message (D81, D88):

| Bits | Meaning |
|---|---|
| all zero | the whole disk (the root folder) |
| 60–61 | kind: 1 folder, 2 file |
| 28–59 | a file's size |
| 0–27 | the first cluster |

So there is nothing to fill up and nothing to mix up between programs, and
a program cannot widen a ticket: the badge is not its to change.

**Paths** are short (8.3) names separated by `/`. `.`, `..` and empty parts
are refused, so nothing can climb out of a folder (D88).

### The FAT32 reader

`minios-fat` treats every disk as hostile: every number read is checked
before use, every walk along a cluster chain is bounded and loops are
caught, and nothing can panic on bad data (D82, D83). It is `no_std`,
forbids `unsafe`, and is tested on the Mac with hand-made traps and 20,000
randomly damaged disks. Long file names are not supported, which keeps it
small.

## Invariants

- The kernel copies messages; no memory is ever shared.
- A message's badge is the one on the ticket it was sent through.
- A caller never waits past its timeout, its server's end, or its own end.

## Failure modes

| Failure | Result |
|---|---|
| The server crashes or ends | Waiting and later callers get `NoServer` |
| The server never answers | The caller gets `TimedOut` after its own limit |
| The disk is damaged or crafted | The file system answers `BROKEN_DISK` or crashes; the kernel and other programs are unaffected |
| A message too big for the receiver | Refused to its caller with `TooBig` |

## Security

Attacks C3 (confused deputy), D-2 (malicious file system image), D-3 (path
tricks); the B6a section of [SECURITY.md](../../SECURITY.md), including its
gap that folder confinement assumes a well-formed disk.

## Tests

`minios-fat` reader tests; `paths_cannot_climb_or_cheat`; the hostile
programs `fs_attacks`, `bad_server`, `stranded`, `deaf_server`,
`late_server`, `patient`, `hoarder`; the SD card test with damaged images.

## Limitations

- **Folder confinement assumes a well-formed disk.** A badge holds only a
  cluster number, so a crafted disk that gives a folder entry another
  folder's cluster would let that folder's ticket reach the other one
  (recorded in SECURITY.md; audit finding F4). Low risk while disks are
  read-only and written by their owner.
- Read-only: no writes, no long names (D82).
- No block cache.

## Decisions

D33, D80 to D83, D86 to D89, D106.
