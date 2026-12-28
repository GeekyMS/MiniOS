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
  the SD card, and a shell that gives each command only what its line
  names. All of it has been attacked again and hardened (B8): waiting costs
  nothing, a server that never answers or a program that prints without
  end cannot stall the rest, and every defense in SECURITY.md names the
  test that attacks it. Next: the x86-64 PC (B9). See [PLAN.md](PLAN.md)
  for the milestones and their status.

## Layout

- `minios-core/`: the scheduler core, shared by the Mac version and the
  kernel. No `unsafe`, no `std`, no third-party code.
- `minios-host/`: runs the core on a Mac (simulator, real processes, demos).
- `minios-fat/`: the FAT32 disk reader, used by the file system program and
  tested on the Mac. No `unsafe`. It also builds the disk and SD card images
  for the kernel and the tests.
- `kernel/`: the bare-metal Raspberry Pi kernel.
- `user/`: programs that run on MiniOS, written in Rust (the file system,
  the shell and its commands, demos, and hostile programs for the tests).
  The kernel's build compiles them and carries them inside it.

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
ended). It starts a copy of the file system for the disk built into the
kernel and one for the SD card's data section, then the shell:

```
minios> ls card:
[ls] DOCS/
[ls] SECRET/
[ls] README.TXT          21 bytes
program ls ended: exited with code 0
minios> cat mem:DOCS/NOTE.TXT
[cat] this note lives in DOCS, the only folder reader was given
program cat ended: exited with code 0
```

`help` lists the commands: `ls`, `cat`, `ps` and `echo`. Files are named
with their disk, `mem:` or `card:`, and each command gets a ticket for only
the folder or file named. Ctrl-C stops a running command. Ctrl-A then X
leaves QEMU.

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
