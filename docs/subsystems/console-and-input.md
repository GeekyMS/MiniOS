# Console and input

## Purpose

The console is how the kernel and programs show text: over the serial
port on both machines, and on the PC also on the screen the firmware set
up. Input is typed keys, from the serial port, and on the PC from the PS/2
keyboard. Only the kernel draws on the screen, and only the holder of the
Keyboard ticket (the shell) can read what is typed (D94, D123).

## Source

| File | Contents |
|---|---|
| [`kernel/src/console.rs`](../../kernel/src/console.rs) | `println!`: serial, and the PC screen |
| [`kernel/src/board/pi/uart.rs`](../../kernel/src/board/pi/uart.rs) | Pi: PL011 UART |
| [`kernel/src/board/pc/uart.rs`](../../kernel/src/board/pc/uart.rs) | PC: COM1 (16550) |
| [`kernel/src/screen.rs`](../../kernel/src/screen.rs), [`board/pc/screen.rs`](../../kernel/src/board/pc/screen.rs) | Text on the PC's screen; the framebuffer |
| [`kernel/src/font.rs`](../../kernel/src/font.rs) | MiniOS's own letters (pure; Mac-tested) |
| [`kernel/src/board/pc/keyboard.rs`](../../kernel/src/board/pc/keyboard.rs) | PC: the PS/2 controller |
| [`kernel/src/keys.rs`](../../kernel/src/keys.rs) | PS/2 scan codes (set 1, US layout) to bytes (pure; Mac-tested) |
| [`kernel/src/keyboard.rs`](../../kernel/src/keyboard.rs) | Typed input, for the Keyboard ticket's holder |
| [`kernel/src/allowance.rs`](../../kernel/src/allowance.rs) | The printing allowance |

## Design

### Output

```mermaid
flowchart LR
    K["kernel println!"] --> C["console::print"]
    W["program Write<br/>(Print ticket)"] -->|"[name] tag, filter,<br/>allowance"| C
    SH["shell Show<br/>(Keyboard ticket)"] -->|"filter, allowance"| C
    C --> S["serial port"]
    C --> SCR["PC screen"]
```

- Printing takes turns: a thread waits for the line to be free, giving way
  meanwhile, instead of pausing interrupts, because the serial port is slow
  and typed input would be lost (D65). Crash reports print at once.
- Program output is tagged `[name]` and filtered to printable ASCII
  (`Write`); the shell's prompt and echo go untagged, filtered to
  printable ASCII, newline and backspace (`Show`). Neither can send
  terminal control sequences.
- The printing allowance lets each program print 8 KB at once, then
  4 KB a second; beyond that its request waits. Nothing is dropped
  (D107).

### The PC screen

- The loader passes the firmware's framebuffer (32-bit pixels); the kernel
  checks it before mapping it, kernel-only. No program ever gets screen
  memory (D123).
- Letters are MiniOS's own: the 95 printable ASCII characters, 5 by 8
  dots, drawn 1 pixel wide and 2 high in an 8 by 16 cell (D119). QEMU's
  default screen gives 160 by 50 letters.
- The screen keeps no copy of what it shows (D124). It scrolls by moving
  the pixels already on screen, half a screen at a time, and draws its
  cursor by inverting pixels. Only the cursor position is in memory, so a
  typed line dropped with Ctrl-C leaves no copy in kernel memory.

### Input

- Serial bytes and PS/2 key codes go into one 256-byte input ring (see
  [Interrupts and time](interrupts-and-time.md)). Key codes are translated
  on a US layout into the bytes a terminal would send: printable letters,
  Enter, Backspace, and Ctrl with a letter (`keys.rs`). Anything else
  types nothing.
- `keyboard.rs` is the ring's only reader, serving `ReadKeys` for the
  Keyboard ticket. Delivered keys are wiped from kernel buffers.
- **PC release builds read only the PS/2 keyboard**; debug and test builds
  also read the serial line, so tests can type (`TAKES_INPUT` in
  `board/pc/uart.rs`, D122). Whoever reaches a release PC's serial port
  cannot type into it.
- A PC without a PS/2 controller works over serial
  (`keyboard: not used: ...`).

## Invariants

- Only the kernel writes to the screen and the serial port.
- Only the Keyboard ticket's holder reads typed input; no copy of a
  dropped line remains.
- Nothing reaching the terminal can be a control sequence, except newline
  and backspace from the shell.

## Failure modes

| Failure | Result |
|---|---|
| Missing or malformed screen description | `screen: not used: <why>`; serial only |
| Missing PS/2 controller | Serial only |
| A program printing without end | Slowed to its allowance |

## Security

The B7 (shell input), B8 (printing allowance) and B9b (screen and keyboard)
sections of [SECURITY.md](../../SECURITY.md).

## Tests

`a_dropped_line_leaves_no_copy_in_memory` and its PC version (the
`keyscan` memory scan), `typed_keys_echo_but_control_codes_do_not`,
`keys_that_type_nothing`, `a_screen_is_checked_before_use`,
`a_release_pc_is_typed_on_at_its_keyboard_and_shows_it_on_screen`,
`a_pc_without_a_ps2_keyboard_is_used_over_serial`, the `font` tests, and
the printing check in the hostile programs suite.

## Limitations

- US keyboard layout only; no USB keyboards (D112).
- One font (more are a to-do, D119).
- Scrolling reads screen memory, which is slow on real PCs; not measured
  (D124).
- What is typed stays visible on the screen until it scrolls away, as on
  any terminal.

## Decisions

D53, D65, D94, D107, D112, D119, D122 to D124.
