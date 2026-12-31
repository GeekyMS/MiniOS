# Interrupts and time

## Purpose

This subsystem takes every exception and interrupt: the 10 ms timer tick
that drives scheduling, typed input from the serial port and the PC's
keyboard, faults from programs, and faults in the kernel itself. Its rule
is that every exception is handled deliberately: anything unexpected stops
the machine instead of being ignored (D55).

## Source

| File | Contents |
|---|---|
| [`kernel/src/interrupts.rs`](../../kernel/src/interrupts.rs) | Common handler: timer, input, flood handling (PC) |
| `kernel/src/arch/aarch64/vectors.s`, `kernel/src/arch/x86_64/vectors.s` | Exception entry: save registers, call Rust, restore |
| [`kernel/src/arch/aarch64/timer.rs`](../../kernel/src/arch/aarch64/timer.rs) | Pi: the processor's generic timer |
| [`kernel/src/arch/x86_64/timer.rs`](../../kernel/src/arch/x86_64/timer.rs), [`board/pc/clock.rs`](../../kernel/src/board/pc/clock.rs) | PC: TSC for the clock, local APIC timer for the tick, both calibrated against the 8254 |
| [`kernel/src/board/pi/interrupts.rs`](../../kernel/src/board/pi/interrupts.rs) | Pi: per-core and device interrupt controllers |
| [`kernel/src/board/pc/interrupts.rs`](../../kernel/src/board/pc/interrupts.rs) | PC: local APIC and I/O APIC; the 8259s masked; filter-format entries |
| [`kernel/src/ring.rs`](../../kernel/src/ring.rs) | The 256-byte input buffer between the handler and the reader |
| [`kernel/src/crash.rs`](../../kernel/src/crash.rs) | Crash reports |

## Design

### Sources

| Source | Pi 3 | PC |
|---|---|---|
| Tick | Generic timer, 10 ms | Local APIC timer, 10 ms |
| Clock | Generic timer counter | TSC, calibrated at boot |
| Serial input | PL011 UART | COM1 (16550) through the I/O APIC |
| Keyboard | — | PS/2 controller through the I/O APIC |
| Anything else | Stops the kernel | Stops the kernel |

On the PC, the device lines go through the IOMMU's interrupt filter once
the disk is started (see [IOMMU and DMA](iommu.md)).

### The handler

`interrupts::handle` runs with interrupts masked, so it is never
interrupted itself:

1. The timer advances the clock.
2. Serial bytes and PS/2 key codes move into `INPUT`, a fixed 256-byte
   ring. When it is full, input is held at the device (the UART's input
   interrupt is switched off; the PS/2 controller keeps its next key) until
   the reader makes room, so a full buffer cannot bring the interrupt
   straight back for every byte.
3. PC: flood accounting, below.
4. An interrupt from a source that was never switched on panics: ignoring
   it would bring it straight back, for ever.
5. The reader (the shell, through `ReadKeys`) is woken if input arrived.
6. Last, the tick goes to the scheduler (`threads::on_tick`), which may
   switch threads.

Work per interrupt is bounded (at most 32 key codes per keyboard
interrupt), so constant input cannot take over the kernel.

### Flood handling on the PC (D132)

The two input lines are handled the hybrid way, as network drivers do
(interrupt mitigation, NAPI): interrupts while input comes at a normal
pace, polling while a line floods.

```mermaid
stateDiagram-v2
    [*] --> Interrupting
    Interrupting --> Polled: more than 64 interrupts in one 10 ms tick<br/>(line masked at the I/O APIC)
    Polled --> Polled: tick, poll finds input
    Polled --> Interrupting: tick, poll finds nothing<br/>(line unmasked, drained once more)
```

A line in the polled state costs one poll per tick, however hard it is
pushed. The extra drain on re-arm matters because the lines are
edge-triggered: a byte that arrived just before unmasking would raise no
interrupt and wait for ever. Real input stays far below the budget: at
the serial port's full speed with its FIFO, about 8 interrupts per tick.

### Faults

| Where | Result |
|---|---|
| In a program | The program is ended with a reason (`touched kernel memory`, `ran off its stack`, `used a forbidden instruction`, …); the kernel carries on (D67) |
| In the kernel | A crash report on its own emergency stack, then the machine stops for good (D48) |

Crash reports in development builds include registers and addresses; in
release builds only the kind of fault, so they give nothing away (D52).
Crash output does not wait for the console lock.

## Invariants

- Only the timer and the input devices are switched on.
- The handler never blocks and never switches threads until its last step.
- `INPUT` has exactly one writer (the handler) and one reader (the
  keyboard ticket's holder).

## Failure modes

| Failure | Result |
|---|---|
| Unknown interrupt source | Panic |
| Input buffer full | Input held at the device; nothing lost on the serial line (it waits in the port), bytes that arrive past the port's own buffer are counted as lost |
| A flooding device | Switched to polling; the kernel carries on |
| A stuck or missing PS/2 controller | Every wait is bounded; a missing controller is reported (`keyboard: not used: ...`) and the PC works over serial |

## Security

The B2 section of [SECURITY.md](../../SECURITY.md) (every exception
handled, crash reports, registers preserved) and the flood rows of B8, B9b
and B9c.

## Tests

`interrupts_leave_every_register_intact`, `faults_are_reported_and_stop_the_kernel`,
`a_crash_prints_the_error_and_stops_for_good`, `release_crash_reports_give_nothing_away`,
`typed_keys_echo_but_control_codes_do_not`, `a_flood_of_input_cannot_crash_or_stall_the_kernel`
(Pi); `pc_interrupts_leave_every_register_intact`, `pc_faults_are_reported_and_stop_the_kernel`,
`a_flood_of_input_cannot_stall_the_pc_kernel`, `a_flood_of_input_is_polled_and_the_pc_carries_on`,
`a_pc_without_a_ps2_keyboard_is_used_over_serial` (PC).

## Limitations

- The Pi 4 has no interrupts yet (D54).
- Flood handling exists on the PC only. On the Pi, a flood is absorbed by
  holding input at the UART.
- A flood of PS/2 keys is not tested; only the serial line is.

## Decisions

D51 to D55, D63, D64, D132.
