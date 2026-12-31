# Requests

A *request* is MiniOS's system call: how a program asks the kernel to do
something. This page lists every request, laid out the same way for each.
It is checked against `requests::decode` and `programs::Program::serve` in
the kernel. The concepts behind requests are in
[Programs](../subsystems/programs.md) and [Tickets](../subsystems/tickets.md).

Source: [`kernel/src/requests.rs`](../../kernel/src/requests.rs) (decoding,
limits, refusal numbers), [`kernel/src/programs.rs`](../../kernel/src/programs.rs)
(what each does), [`user/runtime/src/lib.rs`](../../user/runtime/src/lib.rs)
(the program-side wrappers).

## Calling convention

| | Raspberry Pi (AArch64) | PC (x86-64) |
|---|---|---|
| Instruction | `svc #0` | `int 0x80` (D120) |
| Request number | `x8` | `rax` |
| Arguments 1–5 | `x0`–`x4` | `rdi`, `rsi`, `rdx`, `rcx`, `r8` |
| Answer | `x0` | `rax` |
| Second answer (requests marked ②) | `x1` | `rdx` |

- An answer that is negative as a signed 64-bit number is a **refusal**:
  the program goes on, and the value is the negated refusal number below
  (D67). Programs written in Rust get it as `Err(number)` from the runtime.
- Requests marked ② also answer in the second register. The second answer
  register is not changed by other requests.
- On the PC, the request interrupt is the only interrupt vector a program
  may raise. Any other entry, and any forbidden instruction, ends the
  program.
- Requests that name memory (a buffer address and a length or room) are
  checked against the program's own pages before anything is copied. A bad
  address is refused with `BadAddress`. The kernel never follows a pointer
  found inside a buffer.

## Refusals

| Number | Name | Meaning |
|---|---|---|
| 1 | `NotARequest` | Unknown request number |
| 2 | `BadAddress` | A buffer is not entirely in the program's own memory, with the right access |
| 3 | `TooBig` | A length, count or page number is over its limit, or an answer does not fit the room given |
| 4 | `OverLimit` | The program's memory limit does not allow it |
| 5 | `NoMemory` | The kernel is out of memory for it |
| 6 | `NoTicket` | The number is not a ticket the program holds, or not the right kind |
| 7 | `NoRoom` | The program's ticket list (16 entries) is full |
| 8 | `NoServer` | Nobody serves the talking point any more (D86) |
| 9 | `NoCaller` | A reply with no message waiting for it |
| 10 | `DiskFailed` | The disk did not deliver the block, or is not there (D91) |
| 11 | `TimedOut` | No answer came within the time the caller gave (D106) |

## Limits

| Constant | Value | Applies to |
|---|---|---|
| `MAX_WRITE` | 1024 bytes | `Write`, `Show` |
| `MAX_MESSAGE` | 1024 bytes | `Call`, `Receive`, `Reply`, each way (D88) |
| `MAX_KEYS` | 256 bytes | `ReadKeys` |
| `MAX_TEXT` | 256 bytes | `StartWith`, `Text` (D100) |
| `MAX_ENTRY` | 64 bytes | `ListPrograms` (D97) |
| `MAX_GROW_PAGES` | 256 pages | `Grow` |
| `tickets::SLOTS` | 16 tickets | every program's ticket list |
| disk block | 512 bytes | `ReadBlock` |

## Summary

| No. | Request | Ticket | Answer |
|---|---|---|---|
| 0 | [`Exit`](#0-exit) | — | does not return |
| 1 | [`Write`](#1-write) | Print | bytes written |
| 2 | [`GiveWay`](#2-giveway) | — | 0 |
| 3 | [`Sleep`](#3-sleep) | — | 0 |
| 4 | [`Grow`](#4-grow) | — | address of the new memory |
| 5 | [`Start`](#5-start) | Start | number of the new Child ticket |
| 6 | [`Wait`](#6-wait) ② | Child | how it ended, and its exit code |
| 7 | [`Call`](#7-call) ② | Talk | answer length, and a ticket handed back |
| 8 | [`Receive`](#8-receive) ② | Serve | message length, and the caller's badge |
| 9 | [`Reply`](#9-reply) | Serve | 0 |
| 10 | [`Drop`](#10-drop) | any that may leave | 0 |
| 11 | [`ReadBlock`](#11-readblock) ② | Disk | 0, and the disk's block count |
| 12 | [`StartWith`](#12-startwith) | Start | number of the new Child ticket |
| 13 | [`Text`](#13-text) | — | text length |
| 14 | [`ReadKeys`](#14-readkeys) | Keyboard | keys read |
| 15 | [`Show`](#15-show) | Keyboard | bytes shown |
| 16 | [`Stop`](#16-stop) | Child | 0 |
| 17 | [`Check`](#17-check) ② | Child | as `Wait`, or 3 if still running |
| 18 | [`ListPrograms`](#18-listprograms) | Programs | entry length, 0 past the last |

The runtime has wrappers for every request except `GiveWay` and `Grow`,
which only the hostile test programs use (through `user/attacks`).

---

### 0 `Exit`

Ends the program.

- **Arguments:** exit code.
- **Notes:** the code is reported to the starter's `Wait`. Every program
  this one started is stopped and cleaned up before its memory is freed
  (D76).

### 1 `Write`

Shows text on the console, tagged with the program's name.

- **Arguments:** ticket, address, length.
- **Ticket:** Print.
- **Answer:** length.
- **Refusals:** `TooBig` (length over 1024), `NoTicket`, `BadAddress`.
- **Notes:** each line is shown as `[name] text`. Any byte that is not
  printable ASCII becomes `?`, so a program cannot send terminal control
  sequences or pass for the kernel. A final newline is dropped. Output is
  paced by the printing allowance (8 KB at once, then 4 KB a second): over
  it, the request waits; nothing is dropped (D107).

### 2 `GiveWay`

Lets other threads run.

- **Answer:** 0.

### 3 `Sleep`

- **Arguments:** milliseconds.
- **Answer:** 0.
- **Notes:** ends early if the program must end (its starter ended, or it
  was stopped).

### 4 `Grow`

Adds memory to the program's extra-memory area.

- **Arguments:** pages (1–256).
- **Answer:** the address of the first new page.
- **Refusals:** `TooBig` (0 or over 256 pages, or past the area's 512 MB),
  `OverLimit`, `NoMemory`.
- **Notes:** new pages are zeroed. They count against the program's memory
  limit (D69).

### 5 `Start`

Starts a built-in program, lending it memory and some tickets.

- **Arguments:** ticket, memory limit in bytes, chosen tickets (bit *n* set
  = pass on ticket *n*).
- **Ticket:** Start (names the program, D78).
- **Answer:** the number of a new Child ticket for it.
- **Refusals:** `NoTicket` (not a Start ticket; or a chosen ticket is not
  held, is a Child, Serve or Keyboard ticket, or a bit above 15 is set),
  `NoRoom`, `OverLimit`, `NoMemory`.
- **Notes:** the limit is rounded down to whole pages and lent from this
  program's own limit until `Wait` returns it (D69). Chosen tickets are
  copied, numbered from 0 in the same order (D74, D75).

### 6 `Wait`

Waits for a program this one started.

- **Arguments:** ticket.
- **Ticket:** Child.
- **Answer:** `(0, exit code)` if it exited, `(1, 0)` if it failed (a
  fault ended it), `(2, 0)` if it was stopped.
- **Refusals:** `NoTicket`.
- **Notes:** uses the ticket up and returns the lent memory. Answers
  `(2, 0)` at once if the waiting program must itself end.

### 7 `Call`

Sends a message to a talking point and waits for the answer (D80).

- **Arguments:** ticket, address, length, room, timeout in ms
  (`u64::MAX` waits for ever).
- **Ticket:** Talk.
- **Answer:** the answer's length, which replaces the message in the
  buffer; and the number of a new Talk ticket handed back with it, or
  `u64::MAX`.
- **Refusals:** `TooBig` (length over 1024; the answer does not fit the
  room; the message does not fit the server's room), `NoTicket`,
  `BadAddress`, `NoServer` (nobody serves the point, or the server ended
  or skipped this message), `TimedOut` (D106), `NoRoom` (a ticket was
  handed back but the list is full), `NoMemory`.
- **Notes:** room is capped at 1024. The kernel stamps the message with
  the ticket's badge, which the server chose and the caller cannot change
  (D81).

### 8 `Receive`

Waits for a message on a talking point this program serves.

- **Arguments:** ticket, address, room.
- **Ticket:** Serve.
- **Answer:** the message's length, and the badge of the caller's ticket.
- **Refusals:** `NoTicket`, `BadAddress`, `NoCaller` (the program must
  end).
- **Notes:** a message bigger than the room is refused to its caller with
  `TooBig`, and the next is taken. If the previous message was never
  answered, its caller is refused with `NoServer`, so no caller is left
  waiting.

### 9 `Reply`

Answers the message this program last received.

- **Arguments:** ticket, address, length, badge for a new Talk ticket to
  hand over (`u64::MAX` for none).
- **Ticket:** Serve, for the point the message came through.
- **Answer:** 0.
- **Refusals:** `TooBig` (length over 1024), `NoTicket`, `NoCaller`,
  `BadAddress`.
- **Notes:** handing over a Talk ticket with a narrower badge is how the
  file system gives out a ticket for one folder or file (D87).

### 10 `Drop`

Gives up a ticket.

- **Arguments:** ticket.
- **Answer:** 0.
- **Refusals:** `NoTicket` (not held, or a Child, Serve or Keyboard
  ticket, which the kernel still needs).

### 11 `ReadBlock`

Reads one block of a disk.

- **Arguments:** ticket, block number, address of a 512-byte buffer.
- **Ticket:** Disk.
- **Answer:** 0, and the number of blocks the disk has.
- **Refusals:** `NoTicket`, `BadAddress`, `TooBig` (block past the end),
  `DiskFailed`.
- **Notes:** block numbers count from the start of the section the ticket
  covers, so nothing outside it can be named (D90, D126).

### 12 `StartWith`

`Start`, also handing the new program a line of text (D100).

- **Arguments:** ticket, memory limit, chosen tickets, text address with
  the text's length in bits 48–63.
- **Ticket:** Start.
- **Answer, refusals:** as `Start`, plus `TooBig` (text over 256 bytes)
  and `BadAddress`.

### 13 `Text`

Copies the text the program was started with.

- **Arguments:** address, room.
- **Answer:** the text's length.
- **Refusals:** `TooBig` (it does not fit the room, capped at 256),
  `BadAddress`.

### 14 `ReadKeys`

Reads typed keys.

- **Arguments:** ticket, address, room, timeout in ms for the first key.
- **Ticket:** Keyboard (only the shell holds it, D94).
- **Answer:** the number of keys read; 0 if the timeout passed.
- **Refusals:** `NoTicket`, `BadAddress`.
- **Notes:** room is capped at 256. The buffer is checked before any key
  is taken, so no key is lost. The kernel's copy is wiped once delivered.

### 15 `Show`

Shows text untagged: the shell's prompt and echo.

- **Arguments:** ticket, address, length.
- **Ticket:** Keyboard.
- **Answer:** length.
- **Refusals:** `TooBig` (over 1024), `NoTicket`, `BadAddress`.
- **Notes:** anything but printable ASCII, newline and backspace becomes
  `?`. Paced like `Write`.

### 16 `Stop`

Stops a program this one started, at once (D98).

- **Arguments:** ticket.
- **Ticket:** Child.
- **Answer:** 0.
- **Refusals:** `NoTicket`.
- **Notes:** the stopped program's own programs end with it (D76). The
  ticket stays until `Wait` or `Check` collects the outcome.

### 17 `Check`

`Wait` without waiting.

- **Answer:** as `Wait`, or `(3, 0)` if the program is still running (the
  ticket is then kept).

### 18 `ListPrograms`

Describes one running program (D97).

- **Arguments:** ticket, index, address, room.
- **Ticket:** Programs.
- **Answer:** the entry's length; 0 past the last program.
- **Refusals:** `NoTicket`, `TooBig` (the entry does not fit the room,
  capped at 64), `BadAddress`.
- **Entry layout:** program number (u32, little-endian), ending (1 byte,
  0 or 1), memory limit in KB (u32), processor time in ms (u32), name (the
  rest). Never an address.
