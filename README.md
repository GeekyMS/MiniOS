# MiniOS

MiniOS is a small operating system written in Rust, built from scratch with
security as its core purpose: every part is designed with the attacks in
[SECURITY.md](SECURITY.md) in mind, and no defense counts until a test has
attacked it. It boots on a Raspberry Pi 3 (in QEMU for now), and an x86-64 PC
is the final target.

It grew out of an H230 project in two parts:

- **Part 1 (done):** process management and scheduling as a normal Mac
  program: a process table, FIFO, Round Robin and CFS schedulers, and real
  child processes.
- **Part 2 (in progress):** the same scheduler core running a real kernel on
  bare metal. Done so far: boot, interrupts and the timer, protected kernel
  memory, kernel threads scheduled by CFS, untrusted programs running in
  their own memory with only the permissions (tickets) they were handed,
  and a file system that runs as an ordinary program, where a ticket for a
  folder reaches nothing outside it, on a disk built into the kernel and on
  the SD card. Next: a shell. See
  [PLAN.md](PLAN.md) for the milestones and their status.

## Layout

- `minios-core/`: the scheduler core, shared by the Mac version and the
  kernel. No `unsafe`, no `std`, no third-party code.
- `minios-host/`: runs the core on a Mac (simulator, real processes, demos).
- `minios-fat/`: the FAT32 disk reader, used by the file system program and
  tested on the Mac. No `unsafe`. It also builds the disk and SD card images
  for the kernel and the tests.
- `kernel/`: the bare-metal Raspberry Pi kernel.
- `user/`: programs that run on MiniOS, written in Rust (the file system,
  demos, and hostile programs for the tests). The kernel's build compiles
  them and carries them inside it.

## Documents

- [PLAN.md](PLAN.md): milestones and status.
- [SECURITY.md](SECURITY.md): the attacks, the defenses, and the known gaps.
- [DECISIONS.md](DECISIONS.md): every design decision, why, and what was
  rejected.
- [EXPERIMENTS.md](EXPERIMENTS.md): test results, defenses broken on purpose
  to check the tests catch it, and bugs found along the way.
- [ARCHITECTURE.md](ARCHITECTURE.md): diagrams of the Part 1 code.
- [TOPIC1.md](TOPIC1.md): the Topic 1 notes on Rust ownership.

## Run the Mac version (Part 1)

```bash
cargo build                                 # also builds the worker the last demo needs
cargo run -p minios-host -- demo table      # the process table
cargo run -p minios-host -- demo sched      # one scheduler at work
cargo run -p minios-host -- demo compare    # FIFO, Round Robin and CFS side by side
cargo run -p minios-host -- demo weights    # CFS priorities
cargo run -p minios-host -- demo real cfs   # real child processes (fifo, rr or cfs)
```

## Boot the kernel (Part 2)

Needs `qemu-system-aarch64` (`brew install qemu`) and:

```bash
rustup target add aarch64-unknown-none-softfloat
rustup component add llvm-tools
```

```bash
cargo kernel                                          # Raspberry Pi 3
MINIOS_MACHINE=raspi4b cargo kernel --features pi4    # Raspberry Pi 4
```

On the Pi 3 it starts a program that starts two more with only the tickets
each should have (one well-behaved, one that tries to read the kernel and is
ended). It starts the file system, and a program that holds the whole disk
gives another a ticket for one folder; that one reads a file in it and
fails to get out of it. It does the same again on the SD card, through a
second copy of the file system that sees only the card's data section. Then
it runs threads of different priority for 5 seconds and echoes what you
type. Press Ctrl-C to leave QEMU.

A demo card image is made and put in the Pi 3's card slot each time.
`MINIOS_CARD=none cargo kernel` leaves the slot empty, and
`MINIOS_CARD=<image> cargo kernel` uses your own image: it must be over
2 GB, with the files in a FAT32 second partition.

## Test

```bash
cargo fmt --check
cargo test --workspace
cargo build -p minios-core -p kernel --target aarch64-unknown-none-softfloat
```

The tests include booting the kernel in QEMU with hostile programs, so QEMU
must be installed.
