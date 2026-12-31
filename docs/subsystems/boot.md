# Boot

## Purpose

Boot takes each machine from its firmware to the kernel's first Rust code
with a known processor state, then brings up memory, threads and
interrupts in a fixed order. Anything unexpected stops the machine rather
than continuing in a state the kernel does not understand.

## Source

| File | Contents |
|---|---|
| [`kernel/src/arch/aarch64/boot.s`](../../kernel/src/arch/aarch64/boot.s) | Pi: first instructions, EL2 to EL1, temporary page tables |
| [`kernel/src/arch/x86_64/boot.s`](../../kernel/src/arch/x86_64/boot.s) | PC: first instructions after the loader, own segment table |
| [`kernel/src/arch/x86_64/cpu.rs`](../../kernel/src/arch/x86_64/cpu.rs) | PC: required processor features and switching them on |
| [`kernel/src/kmain.rs`](../../kernel/src/kmain.rs) | The common start-up sequence |
| [`loader/src/main.rs`](../../loader/src/main.rs), [`plan.rs`](../../loader/src/plan.rs), [`firmware.rs`](../../loader/src/firmware.rs) | The PC's UEFI loader |
| [`kernel/src/handover.rs`](../../kernel/src/handover.rs) | What the loader passes the kernel; compiled into both |
| `kernel/kernel.ld`, `kernel/pc.ld` | Linker scripts |

## Design

### Raspberry Pi

The GPU firmware loads the raw kernel image and starts every core at EL2
with the MMU off. `boot.s`:

1. Pauses interrupts. Only core 0 continues; the others are parked.
2. Requires EL2: anything else is not a boot the kernel understands, and
   stops ("fail closed").
3. Configures EL2 so that EL1 is 64-bit, calls to EL2 and EL3 go to
   parking vectors, and EL1 may use the timer. Floating point is trapped
   (D44). Programs will not be allowed to read the clock or performance
   counters.
4. Zeroes everything not loaded (variables, stacks, heap), builds temporary
   page tables mapping the first 4 MB at its physical address and at
   `KERNEL_BASE`, and drops to EL1.

`kmain` then checks the processor model against the board it was built for,
and stops silently on a mismatch: on the wrong board the serial port is not
where the kernel expects it (D50).

### PC

```mermaid
sequenceDiagram
    participant F as UEFI firmware
    participant L as loader (BOOTX64.EFI)
    participant K as kernel
    F->>F: Secure Boot: check the loader's signature (D116)
    F->>L: efi_main
    L->>L: plan: check the embedded kernel ELF as strictly as a program
    L->>L: place: copy it to physical 1 MB (must end below 8 MB)
    L->>L: boot tables: first 4 GB identity-mapped and at KERNEL_BASE
    L->>L: fill the handover: free memory, screen, ACPI tables and RSDP
    L->>F: get memory map, ExitBootServices
    L->>K: jump to _start, handover address in rdi
    K->>K: own GDT, zero bss/stacks/heap
    K->>K: refuse CPU without NX, SMEP, SMAP, RDRAND (D115, D118)
    K->>K: check the handover before using it
```

- **The loader carries the kernel** inside its own file, so one Secure
  Boot signature covers both (D116, D118). The kernel ELF is embedded at
  build time from `MINIOS_KERNEL`.
- **The loader checks the kernel** as strictly as the ELF loader checks
  programs: it refuses anything that would need fixing up after loading,
  or that does not fit between 1 MB and 8 MB (`plan.rs`).
- **The handover** (`handover::Handover`, magic `MiniOS03`) holds up to 64
  free-memory ranges, the screen the firmware set up, the RSDP address,
  and up to 16 ranges of ACPI table memory (at most 16 MB). The same
  source file is compiled into the loader and the kernel, so both agree on
  its layout. The kernel checks it anyway (`Handover::check`,
  `Handover::firmware_tables`): the magic matches; memory ranges are whole
  pages, in order and not overlapping; the screen uses a pixel layout
  MiniOS knows, is page-aligned, holds its stated size and lies outside
  free memory; ACPI ranges are well formed, total at most 16 MB, lie
  within reach, and overlap neither free memory nor the screen. The kernel
  then uses only free memory below 512 MB.
- **Processor requirements.** NX, SMEP, SMAP and RDRAND are required. A
  processor without one is refused with the reason, for example
  `MiniOS cannot run safely on this processor: it cannot stop the kernel
  from running program code (no SMEP)`. Also switched on: write protection
  in the kernel, no cycle counter for programs, and UMIP where present.
  CET is not used: QEMU's processor lacks it, so it cannot be tested
  (D118).

### Common sequence (`kmain`)

1. PC only: serial port, processor protections, handover check.
2. Memory: frames, heap, the real page tables, then an audit of the
   kernel's page rules.
3. Crash reports enabled; on the PC, the screen.
4. Random number generator; threads; interrupts and the 10 ms tick.
5. The demo thread starts the first programs, a file system for each disk
   and the shell (`demo.rs`). On the PC, starting the disk turns the IOMMU
   on first ([IOMMU and DMA](iommu.md)).

Test builds instead run the check their feature selects (see
[Build](../reference/build.md#kernel-features)).

## Invariants

- The kernel runs only on core 0, at the expected privilege level, on the
  board it was built for.
- Nothing from the firmware is used before it is checked: the handover,
  the screen description, the ACPI tables.
- No interrupt is taken before the kernel's own exception vectors are in
  place.

## Failure modes

| Failure | Result |
|---|---|
| Wrong board (Pi), wrong core, wrong privilege level | Stops without a message |
| PC processor lacks a required protection | Stops with the reason |
| Handover malformed | `MiniOS cannot start: <why>` and stops |
| Loader cannot place the kernel or build its tables | The loader prints the reason and returns to the firmware, which tries its next boot option |
| Page-rule audit fails | Panic with the reason |

## Security

The B1, B9a and B9c sections of [SECURITY.md](../../SECURITY.md): fail
closed on unexpected boots, parked cores, floating point off, required PC
protections, the checked handover, and Secure Boot (E2).

## Tests

`boot_leaves_the_processor_in_the_promised_state`,
`other_cores_sent_into_the_kernel_stop_and_do_not_disturb_core_0`,
`all_cores_stop_when_booted_at_an_unexpected_privilege_level`,
`a_kernel_for_the_wrong_board_stops_silently`,
`calling_a_higher_privilege_level_stops_the_core` (Pi);
`boot_leaves_the_pc_processor_in_the_promised_state`,
`a_pc_without_the_protections_minios_needs_is_refused`,
`the_loader_keeps_unsafe_to_its_firmware_module`,
`secure_boot_starts_only_a_loader_signed_with_the_enrolled_key` (PC);
`firmware_tables_are_grown_to_pages_and_checked`, `a_broken_handover_is_refused`
(Mac); and the loader's unit tests.

## Limitations

- Never run on real hardware. Booting the loader on a VM or a real PC has
  not been tried (D117).
- The Pi 3 has no signed boot (E2). The Pi 4 boots but stops after
  printing (D54).
- The firmware's own DMA window, before the kernel turns the IOMMU on, is
  not closed (D131, a to-do).

## Decisions

D46 to D50, D110, D111, D115, D116, D118, D128, D130.
