# Getting started

This guide builds MiniOS, boots it in QEMU as a Raspberry Pi 3 and as an
x86-64 PC, and runs the tests. Every command here was run on the machine
described under [Tested environment](#tested-environment). Commands are run
from the repository root.

## Tested environment

| | Version used | Pinned in the repository? |
|---|---|---|
| macOS (Apple silicon) | Darwin 25 | — |
| Rust | 1.98.1 (stable) | Yes, `rust-toolchain.toml` |
| QEMU | 11.2.0, from Homebrew | No |
| UEFI firmware | edk2, shipped with Homebrew's QEMU | No |

MiniOS has only been built and tested on macOS. Linux should work for the
Rust side, but the PC runner finds QEMU's UEFI firmware at the path
Homebrew uses (see [PC firmware on other systems](#pc-firmware-on-other-systems)),
and this has not been tried.

## 1. Install the prerequisites

```bash
brew install qemu
```

Rust comes from [rustup](https://rustup.rs). The repository pins the
version, the three targets and `llvm-tools` in `rust-toolchain.toml`;
rustup installs them the first time `cargo` runs in the repository.

| Prerequisite | Needed for |
|---|---|
| `qemu` | Booting either machine, and every boot test. Provides `qemu-system-aarch64`, `qemu-system-x86_64` and the edk2 firmware |
| `aarch64-unknown-none-softfloat` | The Pi kernel, and the programs inside it. The Mac's unit tests build the Pi's programs too |
| `x86_64-unknown-none` | The PC kernel and its programs |
| `x86_64-unknown-uefi` | The PC's UEFI loader |
| `llvm-tools` | `llvm-objcopy`, which turns the Pi kernel into the raw image a Pi loads |

Only for the Secure Boot test (step 5):

```bash
kernel/secure-boot-tools.sh
```

This installs `osslsigncode` with Homebrew if it is missing, and
`virt-fw-vars` into a Python environment of its own under
`target/secure-boot-tools/`. Neither tool ends up in MiniOS (D128).

## 2. Run the scheduler on the Mac

MiniOS began as a scheduler running as an ordinary macOS program. The same
scheduler core now runs the kernel's threads, and the Mac version still
builds and runs:

```bash
cargo build                                 # also builds the worker the last demo needs
cargo run -p minios-host -- demo table      # the process table
cargo run -p minios-host -- demo sched      # one scheduler at work
cargo run -p minios-host -- demo compare    # FIFO, Round Robin and CFS side by side
cargo run -p minios-host -- demo weights    # CFS priorities
cargo run -p minios-host -- demo real cfs   # real child processes (fifo, rr or cfs)
```

`demo real` starts real macOS processes and stops, resumes and kills them
with signals. It cleans up after itself; to make sure, check that this
prints nothing afterwards:

```bash
pgrep -fl 'target/(debug|release)/worker'
```

## 3. Boot the Pi

```bash
cargo kernel
```

This builds the kernel for the Pi 3, builds the demo SD card image, and
starts QEMU's `raspi3b` machine with the card in its slot. The kernel
starts a few demonstration programs, a file system for each disk, then the
shell:

```
hello from MiniOS
board: Raspberry Pi 3, privilege level: EL1
memory: 28 MB for the kernel, 480 MB for programs, kernel heap 0 bytes used
[hello] hello from a program
[hello] it got 8 KB more memory and used it
program hello ended: exited with code 0
program intruder ended: touched kernel memory (at 0x714cfb300c, address 0xffffff8000080000)
[launcher] the intruder I started was stopped, as it should be
program launcher ended: exited with code 0
SD card: reading its data section (2048 blocks from block 4096)
MiniOS shell. Type help to see the commands.
minios>
```

The `intruder` line is expected: that program tries to read kernel memory
and is ended. Its addresses change from boot to boot, because program
layouts are random. Try:

```
minios> ls card:
[ls] DOCS/
[ls] SECRET/
[ls] README.TXT          21 bytes
program ls ended: exited with code 0
minios> cat mem:DOCS/NOTE.TXT
[cat] this note lives in DOCS, the only folder reader was given
program cat ended: exited with code 0
minios> ps
```

The commands are `ls`, `cat`, `ps`, `echo` and `help`; see
[Shell](subsystems/shell.md). **Ctrl-C** stops the running command (it goes
to MiniOS, not to QEMU). **Ctrl-A, then X** leaves QEMU.

Variants:

```bash
MINIOS_CARD=none cargo kernel                         # no SD card: "SD card: not used: no card found"
MINIOS_CARD=path/to/image cargo kernel                # your own card image (see Build reference)
MINIOS_MACHINE=raspi4b cargo kernel --features pi4    # the Pi 4: boots, prints, stops (no interrupts yet)
```

## 4. Boot the PC

```bash
cargo pc
```

This builds the PC kernel, builds the UEFI loader with the kernel inside
it, writes a GPT disk image with the loader in its boot partition and demo
files in MiniOS's partition, and starts QEMU's `q35` PC with UEFI firmware
and an Intel IOMMU. After the firmware's own messages:

```
MiniOS loader
hello from MiniOS
board: PC, privilege level: ring 0
screen: 160 by 50 letters
memory: 23 MB for the kernel, 480 MB for programs, kernel heap 0 bytes used
...
IOMMU: 1 unit(s) on, every device blocked but the disk; the firmware does not say it kept DMA protection on while it ran
disk: reading its data section (2048 blocks from block 71680)
MiniOS shell. Type help to see the commands.
minios> cat card:DOCS/NOTE.TXT
[cat] this note lives on the PC's disk, in DOCS
```

On the PC, `card:` is the MiniOS partition of the SATA disk. The name is
left over from the Pi, and `help` still calls it "the SD card".

Variants:

```bash
MINIOS_CPU=qemu64 cargo pc     # an older processor: refused, with the reason (no SMEP)
MINIOS_SCREEN=1 cargo pc       # opens QEMU's window: the PC's screen and PS/2 keyboard
cargo pc --release             # release build: typing only from the PC's keyboard (D122)
```

The last two open a QEMU window and were not checked when this guide was
last verified. A release build ignores typing in the terminal by design;
click into QEMU's window to type.

## 5. Run the tests

```bash
cargo fmt --all --check
cargo test --workspace
cargo build -p minios-core -p kernel --target aarch64-unknown-none-softfloat
cargo build -p kernel --target x86_64-unknown-none
```

`cargo test --workspace` runs the Mac unit tests and every boot test. The
boot tests start QEMU many times, as both machines, with hostile programs,
damaged disks and deliberately broken kernels. They take several minutes.
The Secure Boot test needs `kernel/secure-boot-tools.sh` to have been run
once, and fails with a message saying so otherwise.

Run one suite or one test:

```bash
cargo test -p minios-host --test pc_boot                      # every PC boot test
cargo test -p minios-host --test kernel_boot hostile_programs  # tests whose name contains this
cargo test -p kernel                                          # the kernel's own unit tests, on the Mac
```

[Testing](reference/testing.md) describes each suite. When a boot test
fails, its whole serial output is kept in `target/failed-boots/`, and the
path is printed.

After running tests, check that nothing was left behind:

```bash
pgrep -fl 'target/(debug|release)/worker'
pgrep -fl qemu-system
```

## Troubleshooting

**A timing test fails when the whole suite runs, and passes alone.** Two
checks depend on how busy the machine is: the PC's printing allowance
check in `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on`,
and `ls card:` in `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard`.
Rerun the test on its own. See [Testing](reference/testing.md#known-timing-flakes).

**`no virt-fw-vars: run kernel/secure-boot-tools.sh first (D128)`.** Run
that script once.

**A build for the Pi or the PC fails before compiling any MiniOS code.**
Check that the three Rust targets from step 1 are installed:
`rustup target list --installed`.

### PC firmware on other systems

`kernel/run-pc.sh` and the PC boot tests look for the firmware at
`$(dirname $(command -v qemu-system-x86_64))/../share/qemu/edk2-x86_64-code.fd`,
which is where Homebrew puts it. Other packagings put edk2 elsewhere (for
example, Debian's `ovmf` package). This has not been tried; the script
would need that path.
