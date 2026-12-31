# Testing

MiniOS is tested at two levels: unit tests of pure code on the Mac, and
boot tests that build a kernel variant, boot it in QEMU and check its
serial output. Attacks are tests: a defense counts in
[SECURITY.md](../../SECURITY.md) only once a test attacks it (D104).

## Running tests

```bash
cargo test --workspace                                   # everything (several minutes)
cargo test                                               # Mac-only crates (core, host, fat)
cargo test -p kernel                                     # kernel unit tests, on the Mac
cargo test -p minios-host --test kernel_boot             # Pi boot tests
cargo test -p minios-host --test pc_boot                 # PC boot tests
cargo test -p minios-host --test pc_boot hostile         # tests whose name contains "hostile"
```

Prerequisites are in [Getting started](../getting-started.md). The Secure
Boot test also needs `kernel/secure-boot-tools.sh` to have been run.

## Suites

Counts are from a full run on 2026-12-30.

| Suite | Tests | What it covers |
|---|---|---|
| `minios-core` unit tests | 86 | Process table, state machine, ready queue, indexed heap, FIFO / Round Robin / CFS, invariants |
| `minios-host/tests/scheduling.rs` | 12 | The schedulers driven by the simulator: who runs when, and for how long |
| `minios-host/tests/real_processes.rs` | 12 | Real macOS `worker` processes: every test finishes or kills its workers and checks none are left |
| `minios-fat` unit tests and `tests/reader.rs` | 11 + 14 | The FAT32 reader on good and hostile disks (loops, chains off the disk, lying sizes), and random damage |
| `kernel` unit tests | 101 | Pure kernel modules on the Mac: page-table rules for both processors, program layout, ELF loader (with 50,000 damaged files), heap, frames, tickets, requests, the SD driver against a fake card, MBR and GPT parsing, ACPI and VT-d formats, handover checks, key codes, the font |
| `loader` unit tests | 7 | The loader's checks of the kernel file |
| `minios-host/tests/shell_line.rs` | 11 | The shell's line editing and parsing, compiled from the shell's own source |
| `minios-host/tests/kernel_boot.rs` | 28 | Pi boot tests (below) |
| `minios-host/tests/pc_boot.rs` | 25 | PC boot tests (below) |
| `minios-host/tests/security_doc.rs` | 2 | Every row of `SECURITY.md` marked tested names tests that exist |

## How boot tests work

Each boot test:

1. Builds a kernel variant with a [test feature](build.md#kernel-features)
   into its own target directory (`target/kernel-tests/<name>` or
   `target/pc-tests/<name>`), so tests can run in parallel.
2. Boots it in QEMU with serial output captured, and for some tests a
   socket to type into the serial port, a disk image, or an extra device
   (QEMU's `edu` device plays a hostile DMA device).
3. Checks the output: expected lines, absence of forbidden ones, how the
   kernel stopped. Test kernels leave QEMU with an exit code through a
   debug device that release builds do not contain (D49); release builds
   are checked for having no such call.
4. Times out after 30 s (Pi) or 60 s (PC) waiting for any expected line.

In-kernel suites (`test-programs`, `test-threads`) print one line per
check, `ok   …` or `FAIL …`, and the host test asserts every check passed.
For example, the attack suite expects 19 `ok` lines on the Pi and 29 on
the PC, from "the first program starts" to, on the PC, "a hostile device
faking any other interrupt is blocked".

When a boot test fails, its whole serial output is saved in
`target/failed-boots/` and the path is printed.

### Main boot tests

The Pi and the PC run the same tests where the feature exists on both
(D110). The PC suite's names usually add `on_a_pc`.

| Test (Pi name) | Checks |
|---|---|
| `hostile_programs_are_ended_and_the_kernel_carries_on` | The attack suite: the hostile programs in `user/attacks` and small assembly programs built into the kernel (reading the kernel, forbidden instructions, forged tickets, bad requests, malicious servers, programs starting programs without end, flooding), each ended or refused while the kernel carries on, plus in-kernel checks. On the PC, also the IOMMU and DMA attacks |
| `the_release_kernel_boots_on_a_pi_3_into_the_shell` | A release build boots to the shell, has no debug exit, runs commands |
| `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` | Ctrl-C stops a never-ending command; a command cannot read keys |
| `a_dropped_line_leaves_no_copy_in_memory` | A typed line dropped with Ctrl-C leaves no copy anywhere in memory |
| `the_real_shell_is_restarted_three_times_then_given_up_on` | The keeper's restart limit (D99) |
| `faults_are_reported_and_stop_the_kernel` | Kernel faults print a report and stop the machine |
| `the_kernel_cannot_change_its_code_or_run_its_data` | W^X inside the kernel |
| `kernel_memory_is_wiped_refused_and_big_enough` | Memory is wiped before use and when freed; exhaustion is refused |
| `threads_share_the_processor_and_keep_out_of_each_others_way` | Preemption, guard pages, thread limits |
| `the_kernel_cannot_see_program_memory` | Program memory is out of the kernel's view outside the window (D68) |
| `no_new_unsafe_has_crept_in` | Counts `unsafe` per file against a list with reasons |
| `the_sd_card_is_read_and_bad_cards_change_nothing_else` | Good, damaged and missing SD cards |
| `secure_boot_starts_only_a_loader_signed_with_the_enrolled_key` (PC) | Signed loader boots; tampered, unsigned and wrongly signed ones are refused |
| `a_flood_of_input_is_polled_and_the_pc_carries_on` (PC) | Interrupt flood handling (D132) |

The full list is in the two test files; `SECURITY.md` maps each defense to
its tests.

## Deliberate breakage

Defenses are also checked by breaking them on purpose and confirming a
test fails. Those experiments are recorded in
[EXPERIMENTS.md](../../EXPERIMENTS.md), not kept in the code.

## Timing tests and QEMU's clock

The thread checks on both machines
(`threads_share_the_processor_and_keep_out_of_each_others_way` and its PC
twin) have time limits: the longest wait for the processor, fair shares,
sleep length. QEMU normally ties the machine's clock to the host's, so a
busy host that pauses QEMU makes threads look late. These two tests run
QEMU with `-icount shift=1,sleep=off` (D137): the clock moves 2 ns per
instruction run, so the numbers measure MiniOS's scheduler alone and come
out the same on any machine, under any load. That the clock keeps real
time is checked apart, on the host's clock, by `the_kernel_keeps_real_time`
and `a_pc_keeps_real_time`.

## Known timing flakes

These checks depend on how fast QEMU runs, and have failed only when the
whole workspace's tests ran at once. All passed when rerun alone.

| Check | In test | Why |
|---|---|---|
| "a program that prints too much is slowed down, and others still print" | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` | Compares two programs' times; load on the Mac skews them |
| `ls card:` answering in time | `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` | The file system's 5 s answer limit |
| The Pi's attack suite finishing in time | `hostile_programs_are_ended_and_the_kernel_carries_on` | The printing flood is paced in real time, and a loaded Mac runs QEMU slower |

## Checks after running tests

```bash
pgrep -fl 'target/(debug|release)/worker'   # real-process tests leave no workers
pgrep -fl qemu-system                         # boot tests leave no QEMU
```

## Before committing

```bash
cargo fmt --all --check
cargo test --workspace
cargo build -p minios-core -p kernel --target aarch64-unknown-none-softfloat
cargo build -p kernel --target x86_64-unknown-none
```

`cargo clippy --workspace --all-targets -- -D warnings` is clean, and
release builds can be checked for reproducibility with
`kernel/check-reproducible.sh` (see [Build](build.md#reproducible-builds)).

## CI

[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) runs on every
push and pull request, on GitHub's macOS 26 runner (Apple silicon), with
the pinned Rust (D135). It has two jobs:

| Job | What it runs |
|---|---|
| Lint, build and test | `cargo fmt --check`; clippy with warnings as errors, for the workspace and for the kernel's main feature sets on both machines and the loader; both builds; `cargo test --workspace --no-fail-fast`, every QEMU boot and the Secure Boot test included, one test at a time |
| Reproducible build | `kernel/check-reproducible.sh`: the commit built twice in different folders, the four shipped files compared |

Each run's page shows a table of results per test file, made from `cargo
test`'s own output by
[`.github/scripts/test-summary.sh`](../../.github/scripts/test-summary.sh),
and the names of failed tests. The serial output of failed boots
(`target/failed-boots/`) is attached as `failed-boots`. Failed tests are
not retried: a timing test that fails under load is reported as failed.
