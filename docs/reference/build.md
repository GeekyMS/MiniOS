# Build

How MiniOS is built: the Cargo aliases and runners, features, environment
variables, the disk images, and the toolchain. Checked against
[`.cargo/config.toml`](../../.cargo/config.toml),
[`kernel/Cargo.toml`](../../kernel/Cargo.toml),
[`kernel/build.rs`](../../kernel/build.rs) and the runner scripts.
Step-by-step instructions are in [Getting started](../getting-started.md).

## Toolchain

| Requirement | Notes |
|---|---|
| Rust 1.98.1 | Pinned in [`rust-toolchain.toml`](../../rust-toolchain.toml), with the targets and components below: rustup installs them on the first build (D135) |
| Targets `aarch64-unknown-none-softfloat`, `x86_64-unknown-none`, `x86_64-unknown-uefi` | Pi kernel and programs; PC kernel and programs; PC loader |
| Component `llvm-tools` | `llvm-objcopy`, for the Pi's raw image |
| QEMU with edk2 firmware | Developed with 11.2.0 from Homebrew |
| `osslsigncode`, `virt-fw-vars`, `openssl` | Secure Boot test only; `kernel/secure-boot-tools.sh` sets up the first two |

Editions: every crate uses Rust 2024.

## Reproducible builds

Release builds are byte-for-byte reproducible (D135): the same commit,
built with the pinned toolchain anywhere, gives identical files. This
covers the four files MiniOS ships: the Pi kernel and its raw image, the
PC kernel and the PC loader. To check:

```bash
kernel/check-reproducible.sh <new folder>
```

It clones the current commit twice, at different paths, builds both and
compares the SHA-256 sums. Three things make it work:

| What would differ | How it is removed |
|---|---|
| The repository's folder, in the programs' file paths | `kernel/build.rs` builds the programs with `--remap-path-prefix` |
| The programs' internal name for `minios-fat`, which Cargo makes from its full path because it lies outside `user/`; the name sets the order of the code | `user/minios-fat` is a link to `../minios-fat`, so the path is inside the workspace |
| The loader's build date and its link to a separate debug file | [`loader/build.rs`](../../loader/build.rs) passes `/DEBUG:NONE` and `/Brepro` to the linker, in release builds only |

Development builds are not reproducible and keep all their debug
information. Checked on macOS only, where GitHub's CI runner and the
development Mac build the same SHA-256 sums; Linux has not been compared.

## Workspaces

The repository holds two Cargo workspaces:

- **The main workspace** (`Cargo.toml`): `minios-core`, `minios-host`,
  `minios-fat`, `kernel`, `loader`. Default members are the first three,
  so `cargo build` and `cargo test` without `--workspace` stay on the Mac.
- **`user/`**: the programs that run on MiniOS. Built by the kernel's
  `build.rs`, never directly. Its `.cargo/config.toml` builds
  position-independent executables with each segment on its own page and
  nothing writable and executable (D70, D85).

## Aliases and runners

| Command | What it does |
|---|---|
| `cargo kernel` | Builds `kernel` for `aarch64-unknown-none-softfloat` and runs [`kernel/run-qemu.sh`](../../kernel/run-qemu.sh): converts the ELF to a raw image, builds the demo SD card (Pi 3 only), starts `qemu-system-aarch64 -M raspi3b` |
| `cargo pc` | Builds `kernel` for `x86_64-unknown-none` and runs [`kernel/run-pc.sh`](../../kernel/run-pc.sh): builds the loader with the kernel inside it, writes the GPT disk image, starts `qemu-system-x86_64 -M q35` with edk2 and an Intel IOMMU |

Both runners connect QEMU's serial port to the terminal with Ctrl-C passed
to MiniOS. **Ctrl-A, then X** leaves QEMU. Both disks are opened by QEMU in
snapshot mode or rebuilt each run, so the image files are never changed by
MiniOS.

## Environment variables

| Variable | Read by | Effect |
|---|---|---|
| `MINIOS_MACHINE` | `run-qemu.sh` | QEMU machine. Default `raspi3b`; `raspi4b` with `--features pi4` |
| `MINIOS_CARD` | `run-qemu.sh` | SD card image for the Pi 3. Unset: the demo card is built. `none`: empty slot. A path: that image (see [Card images](#pi-sd-card-image)) |
| `MINIOS_CPU` | `run-pc.sh` | QEMU processor model. Default `max`. `qemu64` lacks SMEP and is refused (D115) |
| `MINIOS_SCREEN` | `run-pc.sh` | `1` opens QEMU's window: the PC's screen and PS/2 keyboard |
| `MINIOS_KERNEL` | `loader` build | Path of the kernel ELF the loader embeds. Set by `run-pc.sh` |

## Kernel features

| Feature | Effect |
|---|---|
| `pi4` | Build for the Pi 4 instead of the Pi 3. Boots and prints only (D54). Refused for the PC by `build.rs` |
| `qemu-test` | Base of every test feature: enables the QEMU exit device (D49). Any test feature makes a release build fail to compile |
| `test-programs` | Runs the hostile programs and in-kernel checks instead of the shell (`programcheck.rs`) |
| `test-shell` | The shell with two extra commands: `spin` (never ends) and `shell_attacks`; also the typed-key memory scan (`keyscan.rs`) |
| `test-shell-restart` | Starts the shell without its keyboard ticket, so the keeper must restart it and give up (D99) |
| `test-threads` | Thread checks instead of programs (`threadcheck.rs`) |
| `test-selfcheck` | Checks the processor state boot promises (`selfcheck.rs`) |
| `test-memory` | Checks kernel memory from inside, after the test fills RAM with `0xAA` (`memcheck.rs`) |
| `test-registers` | Checks that interrupts preserve every register |
| `test-release-report` | Development build that reports crashes as a release build does |
| `test-panic`, `test-fault`, `test-cores`, `test-hvc`, `test-smc`, `test-bad-address`, `test-bad-stack`, `test-null`, `test-dma`, `test-write-code`, `test-write-constant`, `test-run-data`, `test-stack-overflow`, `test-heap-overflow`, `test-thread-panic`, `test-thread-overflow`, `test-peek-program`, `test-peek-pool` | One deliberate misbehaviour each, dispatched by `sabotage.rs`; the boot test checks the kernel stops or refuses it as it should |

Not every feature applies to both machines; the boot tests in
`minios-host/tests/` show which machine each is used on.

## Build-time configuration

`kernel/build.rs` sets two `cfg` flags from the target and features:

| Flag | Set for | Enables |
|---|---|---|
| `threads` | Pi 3, PC | Interrupts, threads, typed input |
| `programs` | Pi 3, PC | Programs, the shell, disks |

It also links with `kernel.ld` (Pi) or `pc.ld` (PC), builds every program
in `user/` for the same target (release, `--locked --offline`, with the
kernel's `RUSTFLAGS` removed), and builds the 1 MB memory disk. Both are
embedded in the kernel. Programs are also built for the Pi when the kernel
is built on the Mac for its unit tests.

## Profiles

| Setting | Why |
|---|---|
| `overflow-checks = true` in release, in both workspaces | Integer overflow never wraps silently (A8) |
| `opt-level = 1` for `kernel` and `minios-core` in dev builds | Unoptimized kernel stacks ran three times deeper than real ones, so stack checks measured the wrong thing (D108). Debug assertions stay on |
| `panic = "abort"`, `opt-level = "s"` for `user/` | Programs have no unwinding; small images |

## Disk images

### Pi SD card image

Built by `minios-fat`'s `make-card` (run by `run-qemu.sh`):

| | |
|---|---|
| Size | 4 GB, sparse. QEMU, like real cards, treats anything up to 2 GB as an old (SDSC) card, which MiniOS refuses (D93) |
| Partition table | MBR |
| Partition 1 | Boot section, blocks 2048–4095 |
| Partition 2 | FAT32 data section, 2048 blocks from block 4096. The only part programs can read (D90) |

An image of your own (`MINIOS_CARD=path`) must be over 2 GB with FAT32 in
its second partition.

### PC disk image

Built by `minios-fat`'s `make-pc-disk` (run by `run-pc.sh`) at
`target/x86_64-unknown-none/debug/kernel.img`:

| | |
|---|---|
| Partition table | GPT, with a protective MBR and a backup header |
| Boot partition | EFI system partition, 69,632 blocks from block 2048, FAT32, holding `EFI/BOOT/BOOTX64.EFI`. At least 65,525 clusters, so firmware reads it as FAT32 |
| MiniOS partition | Type GUID `4ACDF21C-D4F6-46EF-B3E0-BAE462A666AD`, 2048 blocks from block 71,680. The only part programs can read (D126) |

The loader alone is at `target/pc-loader/x86_64-unknown-uefi/debug/loader.efi`.
Booting it on another machine or VM, as `EFI/BOOT/BOOTX64.EFI` on a FAT
disk, has not been tried (D117). Without an IOMMU and the MiniOS
partition, such a machine runs with its disk off.

### Memory disk

A 1 MB FAT32 image built at compile time and embedded in the kernel
(D83). Disk 0 (`mem:` in the shell).

## The README's recording

[`docs/media/boot.gif`](../media/boot.gif) is made by
[`kernel/record-boot.py`](../../kernel/record-boot.py) (D136):

```bash
python3 kernel/record-boot.py <new folder>
cp <new folder>/boot.gif docs/media/boot.gif
```

It builds the release PC kernel and loader, boots them in QEMU with no
window, types `help`, `ls card:`, `cat card:DOCS/NOTE.TXT` and `ps` on the
PC's keyboard through QEMU's monitor, and saves a picture of the screen
ten times a second. `ffmpeg` turns the pictures into a GIF that keeps
their real timing, cropped to the 38 rows the session uses. Needs QEMU,
`ffmpeg` and Python's standard library; nothing is deleted.
