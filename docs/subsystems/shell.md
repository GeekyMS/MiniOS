# Shell

## Purpose

The shell is how a person uses MiniOS. It is an ordinary program holding
the only Keyboard ticket. For each command it starts, it hands over
tickets for exactly what the typed line names (a folder, a file, the
program list) and nothing more (D94, D95). A command therefore cannot read
the keyboard, reach a disk it was not named on the line, or outlive a
Ctrl-C.

## Source

| File | Contents |
|---|---|
| [`user/shell/src/main.rs`](../../user/shell/src/main.rs) | Reading keys, running commands, Ctrl-C |
| [`user/shell/src/line.rs`](../../user/shell/src/line.rs) | Line editing and parsing; makes no requests, so it is tested on the Mac as is |
| [`user/commands/src/bin/`](../../user/commands/src/bin/) | `ls`, `cat`, `ps`, `echo` |
| [`kernel/src/demo.rs`](../../kernel/src/demo.rs) | What the shell is given at boot |
| [`kernel/src/keeper.rs`](../../kernel/src/keeper.rs) | Restarts the shell when it ends, within a limit |

## Design

### What the shell holds

The kernel starts the shell with a 1 MB memory limit and these tickets, in
order (`demo.rs`):

| Number | Ticket |
|---|---|
| 0 | Print |
| 1 | Keyboard |
| 2 | Programs |
| 3 … | A Start ticket per command, in the order `ls`, `cat`, `ps`, `echo` (test builds add `spin` and `shell_attacks`) |
| then | Talk ticket for the memory disk's file system, and for the machine's disk if it is in use |

The kernel also gives the shell its command table as its start text:
each command's name and what it is given (`ls:folder cat:file
ps:programs echo:text`).

### Running a command

```mermaid
sequenceDiagram
    participant U as user
    participant SH as shell
    participant FS as file system
    participant K as kernel
    participant C as command (cat)
    U->>SH: cat card:DOCS/NOTE.TXT
    SH->>SH: parse: command cat, kind file, disk card, path DOCS/NOTE.TXT
    SH->>FS: OPEN DOCS/NOTE.TXT (through the card's whole-disk ticket)
    FS-->>SH: OK, file, new ticket (badge = that file)
    SH->>K: StartWith(cat's Start ticket, 128 KB, {Print, file ticket}, text)
    K-->>SH: Child ticket
    loop every 20 ms
        SH->>K: ReadKeys (Ctrl-C?), Check(child)
    end
    C-->>U: [cat] this note lives on the PC's disk, in DOCS
    SH->>K: Drop the file ticket
```

| Command | Given | Does |
|---|---|---|
| `ls disk:folder` | Print, a ticket for that folder | Lists it |
| `cat disk:file` | Print, a ticket for that file | Shows it |
| `ps` | Print, the Programs ticket | Lists running programs: number, state, memory limit, processor time; never an address (D97) |
| `echo text` | Print | Shows its text |
| `help` | (built into the shell) | Lists the commands |

- Paths are written with their disk: `mem:DOCS/NOTE.TXT`, `card:README.TXT`.
  `ls card:` passes the whole disk, as typed (D100).
- Each command may use 128 KB, lent from the shell's 1 MB.
- Typed lines are at most 128 characters. Backspace works; other control
  keys are ignored. Keys typed while a command runs are dropped, except
  Ctrl-C.
- **Ctrl-C** stops the running command at once with `Stop` (D98); its own
  programs end with it. A line being typed is dropped, and no copy of it is
  left in memory.
- Commands' output is tagged (`[cat] ...`); the shell's own prompt, echo
  and messages are untagged, through its Keyboard ticket.

### The keeper

When the shell ends for any reason, the keeper starts a fresh copy with
fresh tickets, at most 3 times a minute. After that the kernel gives up and
says so, so a shell that crashes at once cannot keep the machine busy
(D99). A start of the shell that fails counts as an ending.

## Invariants

- Only the shell holds the Keyboard ticket; it cannot pass it on.
- A command holds only Print plus what its line named.
- The shell keeps only its disk tickets between commands: tickets it
  opened for a command are dropped after it.

## Failure modes

| Failure | Shell says |
|---|---|
| Unknown command | `unknown command: NAME (try help)` |
| No disk named | `say which disk: mem: or card:` |
| Path not found, invalid, or damaged disk | `ls: not found`, `not a valid path`, `the disk is damaged` |
| The file system does not answer in 5 s | `that disk's file system did not answer in time` |
| The file system has ended | `that disk's file system has ended` |
| The command cannot start | `NAME: could not be started` |

## Security

The B7 section of [SECURITY.md](../../SECURITY.md): commands cannot read
the keyboard, reach more than the line names, or survive Ctrl-C; a dropped
line leaves no copy; the keeper's limit.

## Tests

`minios-host/tests/shell_line.rs` (parsing and editing, on the Mac);
`ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard`,
`a_dropped_line_leaves_no_copy_in_memory`,
`the_real_shell_is_restarted_three_times_then_given_up_on`,
`the_release_kernel_boots_on_a_pi_3_into_the_shell`, and their PC versions;
the `shell_attacks` hostile command.

## Limitations

- Four commands, all built into the kernel (D96). No pipes, redirection,
  scripts or background jobs.
- On the PC, the machine's disk is still named `card:`, and `help` calls it
  "the SD card".

## Decisions

D94 to D100, D122.
