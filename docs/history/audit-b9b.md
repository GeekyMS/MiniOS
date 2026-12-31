# MiniOS audit report

> **Historical document.** This audit describes the code at commit
> `338e456` (milestone B9b, 2026-12-29). Its fixes are recorded as D125 in
> [DECISIONS.md](../../DECISIONS.md); file and line references below may no
> longer match the current code.

Brief followed: `audit.md`. Mode: investigation only. No production code
was changed. Everything below was checked against the source at the
commit named, unless marked otherwise.

## 1. Baseline

- **Commit:** `338e456` (B9b), branch `main`, pushed. Working tree: one
  uncommitted change, Raza's own `.gitignore` edit (left alone).
- **Toolchain seen:** rustc 1.98.1, QEMU 11.2.0, edk2 firmware from
  Homebrew. None of these is pinned in the repository.
- **Structure:** `minios-core` (scheduler core, no `std`, no `unsafe`),
  `kernel` (Pi 3 and PC, one code base, `arch/` and `board/` split),
  `loader` (PC UEFI loader), `minios-fat` (FAT32 reader, shared with the
  file-system program), `minios-host` (Mac driver and all boot tests),
  `user/` (programs: runtime, shell, fs, attack programs).
- **Milestones:** B0 to B9b done; B9c (PC disk, IOMMU, Secure Boot) not
  started; its brief is waiting for Raza's decisions.
- **Constraints honoured:** no new dependencies, no rewrites, no history
  changes, no production edits before approval.
- **Tests, run now** (not taken from the experiment log): see section 6.

## 2. Findings, ranked

Severity reflects what is reachable today, not how serious the topic
sounds. None of the findings is a demonstrated way for a program to break
out. Two (F1, F2) are about the strength of a safety check and of a claim
made about it.

### F1. SECURITY.md claims more about the PC page-table check than the code does
- **Severity:** Medium (documentation that overstates a defense). Subsystem:
  security evidence. Introduced in B9b, by me.
- **Where:** `SECURITY.md`, B9b table, row "A program reading, writing or
  running kernel memory" (line 463 at `338e456`).
- **Claim:** "every page of a program's tables is checked to be either the
  program's own or the door, at every boot with programs".
- **What the code does:** `Space::audit` (`kernel/src/space.rs:380-409`)
  checks that each page lies in program memory, not that it is *this*
  program's own (see F2). It runs once, when a program is created
  (`space.rs:185`), not at every boot. The door check (`audit_door`) is
  the one that runs at boot.
- **Fix:** reword the row to say what is checked. Docs only, five minutes.
- **v0.1:** block. A security-first project should not ship a claim its
  code does not back.

### F2. The program page-table audit is weaker than its comment says
- **Severity:** Medium as a defense-in-depth gap. Low as a vulnerability:
  not reachable from the current code. Subsystem: memory isolation.
- **Where:** `kernel/src/space.rs`, `Space::audit` (lines 378-409);
  helpers `link_target_in` and `check_program_page_in` in
  `kernel/src/paging.rs` (lines 518-541).
- **Intended invariant** (the doc comment): "only this program's own
  frames, none of them kernel memory, none writable and runnable".
- **What it actually checks:**
  1. each page entry has one of the three exact program rule sets
     (`check_program_page_in`);
  2. the frame lies in the program-memory pool (`is_program_memory`);
  3. each link points at a table the space owns;
  4. the number of page entries equals the number of frames held, and
     pages plus tables equals the pages charged.
- **What it does not check** (each confirmed by reading the code):
  - (a) **Ownership:** a page entry naming another program's frame passes
    if the count still matches. Nothing compares the frame with the
    space's own `Region::frames`.
  - (b) **Uniqueness:** the same frame mapped twice is not caught, as long
    as the count matches.
  - (c) **Rules per region:** a page with Code rules where Data belongs (or
    the reverse) passes. Any of the three rule sets is accepted anywhere.
    No virtual address is compared with its region.
  - (d) **Level:** entry types are told apart by exact bit pattern, not by
    which level of table they sit in. Two placements would pass the audit
    and would be serious if they ever happened:
    - a page entry placed in a higher-level table: the hardware reads it
      as a link, so the program's own data page becomes one of its page
      tables;
    - a link placed in a last-level table: the hardware maps the table
      itself, writable, into the program.

    Either would let the program write its own page tables.
  - (e) **Table aliasing and cycles:** two entries linking to the same
    table, or a link back up, pass. Pages are counted per table, not per
    walk.
  - (f) **When it runs:** only at creation. Pages added later by `grow`
    are never audited.
- **Why it is not a live bug:** the only writer, `Space::add_page`
  (`space.rs:246-278`), always reaches the last level through `link`, puts
  page entries only there, takes each frame fresh from the allocator, and
  writes the region's rules. Frames are `Frame` values that cannot be
  copied, so a frame cannot have two owners by construction. The audit is
  a second line of defense; the first line holds.
- **Evidence:** reading only. No test feeds `Space::audit` broken tables:
  `space.rs` builds only for the kernel, and its only caller panics on
  failure.
- **Recommended fix:**
  - Make the audit a walk from the top, aware of levels. It would expect
    links only above the last level and pages only at it, and visit each
    table exactly once.
  - Check each page's address and rules against the `Region` record that
    should cover it, and check its frame is the one recorded there.
  - Require every held frame to be seen exactly once.
  - Run it after `grow` too.
  - Write it as a plain function over a table reader, so the Mac can test
    it the way `paging.rs` tests the kernel's tables. Then add one test
    per broken case: (a) to (e), plus a missing page.
- **Cost:** about 100 to 150 lines plus tests. Run time grows with the
  number of pages (a few hundred today), with interrupts on.
- **Simpler alternative:** keep the audit as is and fix only its comment
  and F1. Cheaper, but leaves (d), the worst case, unchecked.
- **v0.1:** recommended before v0.1, Raza's call. It is the check
  SECURITY.md leans on for program isolation.

### F3. Pi: no barrier between writing program page tables and running the program
- **Severity:** Low (correctness; at worst a program wrongly ended).
  Subsystem: AArch64 memory.
- **Where:**
  - `kernel/src/space.rs:246-278`: `add_page` writes entries with plain
    stores through `contents()`.
  - `kernel/src/arch/aarch64/user.s:20-52`: `enter_program` switches
    `ttbr0_el1` and returns to the program.
  - Neither path runs `dsb`. `arch::tables_changed()` (`dsb ishst; isb`)
    exists but is not called for program tables.
- **Rule:** Arm's architecture manual requires a `dsb` after writing page
  tables before the hardware is guaranteed to walk the new entries.
  (General requirement, from memory: the exact section should be checked
  in the Arm ARM before relying on this wording.)
- **What could happen on a real Pi:** right after `grow` or at a program's
  first instruction, the walk misses an entry it has not seen yet; the
  program faults and is ended for "memory not its own". Not a security
  hole: it can only fail closed.
- **QEMU cannot show it:** its walks always see the latest stores.
- **Fix:** call `arch::tables_changed()` once in `run_program` before
  entering the program, or at the end of `add_page`. One line, a few
  cycles.
- **v0.1:** cheap enough to fix now. Mark it "needs real hardware" in the
  hardware checklist.

### F4. Folder tickets assume a well-formed disk
- **Severity:** Low (documentation). Subsystem: file system.
- **Where:** `minios-fat/src/lib.rs` (`find`, `each_entry`) and
  `user/fs/src/main.rs` (`entry_of`, `badge_of`).
- **What holds:** `.`, `..` and empty path parts are refused
  (`lib.rs:277`); entries starting with `.` are skipped (`lib.rs:253`);
  chains are bounded and loops are caught (`walk`); cluster numbers are
  range-checked.
- **What does not:** a crafted disk can give a folder entry the cluster of
  any other folder. A ticket for `DOCS` would then list and read `SECRET`.
  The badge holds only a cluster number, so nothing ties it to a place in
  the tree.
- **Why it is low today:** disks are read-only and written by the owner,
  who can read all of them anyway. It matters once disks are writable or
  come from someone else.
- **Fix:** add one line to SECURITY.md's B6a gaps saying that folder
  confinement assumes a well-formed disk. No code change for v0.1.

### F5. No worst-case budget for the kernel heap
- **Severity:** Low (defense in depth). Subsystem: resource exhaustion.
- **Facts:**
  - The kernel heap is 1 MB (`arch/memory.rs:28`). Request paths reserve
    memory fallibly (`try_reserve` in `programs.rs` and `talk.rs`). The
    scheduler core uses ordinary `Vec`/`BTreeMap`, which would panic if
    the heap ran out.
  - Each mapped program page costs about 16 bytes of kernel heap in
    `Region::frames`, up to 32 with `Vec` growth. That is not counted
    against the program's limit. SECURITY.md mentions "about 500 bytes of
    records" per program, but not this per-page cost.
  - Messages are bounded: one waiting message per program, at most 1 KB
    each.
  - The memory test shows the core fits at its 256-process limit
    (`memcheck.rs`, `full_table`).
- **Why it is not reachable today:** program memory is capped by the fixed
  limits the kernel hands out, about 1.5 MB in the real setup (two file
  systems at 256 KB, the shell at 1 MB, commands lent from it). That is a
  few KB of heap. A heap panic would need the limits raised a long way.
- **Fix options:**
  - (a) a boot test that fills every bound at once (most programs, each
    with a waiting message and an answer, the most pages) and checks the
    heap holds;
  - (b) charge the per-page bookkeeping against the limit;
  - (c) document the budget.

  I would do (a) and (c).
- **v0.1:** not a blocker. Document it.

### F6. Wrong complexity in the indexed heap's comment
- **Severity:** Low (documentation). Subsystem: scheduler core.
- **Where:** `minios-core/src/indexed_heap.rs:25`, which says "removed in
  O(log n)".
- **Fact:** every swap also updates a `BTreeMap` (`pos`), so it is
  O(log² n). With at most 256 processes this is a few dozen steps.
- **Fix:** correct the comment. A slot-indexed map would make it
  O(log n), but it isn't worth it at this size (P2, deferred).

### F7. The security-doc test checks that tests exist, not that they attack the row
- **Severity:** Low (evidence quality). Subsystem: security evidence.
- **Where:** `minios-host/tests/security_doc.rs`. It checks that every
  "Tested" row names tests, and that those tests exist. That is
  traceability, as its own comment says.
- **Weak spot:** in the B5a table, all 17 rows name the same
  `hostile_programs_are_ended_and_the_kernel_carries_on`, which bundles
  many checks.
- **Evidence the rows do mean something:** every milestone's defenses
  were removed one at a time and the suite failed (EXPERIMENTS.md, and the
  B9b mutations this session).
- **Improvement:** let a row name the check's own line (`ok   <check
  name>`), and have the test confirm that line exists in the program
  check. Optional.

### F8. Two tests are timing-sensitive under load
- **Severity:** Low (test reliability).
- **What happened:** the PC threads test (17 QEMUs at once, longest wait
  132 ms) and the Pi SD card test (once, in a full Pi run) each failed
  once and passed every run since. Recorded in EXPERIMENTS.md (B9b). The
  SD card failure's output was not kept, so its cause is unknown.
- **New in this audit:** the Pi attack suite
  (`hostile_programs_are_ended_and_the_kernel_carries_on`) failed once
  inside `cargo test --workspace`, at the `exit_code() == 0` assertion
  (`kernel_boot.rs:651`), so one of the kernel's own checks reported FAIL.
  It then passed 3 runs on its own and 2 full Pi-suite runs. I kept only
  the summary lines of the failing run, so which check failed is unknown.
  That is the same mistake as with the SD card failure.
- **Fix:** keep the bounds, but have the boot tests write the full serial
  output of any failing run to a file (for example under
  `target/pc-tests/`), so the next one can be explained. Consider fewer
  QEMUs at once in CI.
- **Side effect worth knowing:** `cargo test --workspace` stops at the
  first failing test program, so one flaky boot test hides the results of
  every suite after it. `cargo test --workspace --no-fail-fast` runs them
  all.

### F9. Release hygiene gaps
- **Severity:** Low. No CI, no pinned toolchain or firmware version, no
  license, and ARCHITECTURE.md was last changed on 2026-12-19: it shows
  only the Mac scheduler, not the kernel, programs, tickets or the PC.
- **License:** a decision for Raza. Nothing chosen or added.
- **Minor:** the PC's `help` still lists "card: the SD card".

## 3. Release triage

**Confirmed and worth fixing before v0.1**
- F1: correct the overstated SECURITY.md row (docs).
- F3: one-line barrier on the Pi (unverifiable in QEMU).
- F2: stronger page-table audit with Mac tests (Raza's call; recommended).
- F4, F5 and F6 doc lines, and ARCHITECTURE.md brought up to date (F9).

**Near-term, after v0.1 is fine**
- F5(a) heap-budget boot test; F7 row-to-check links; F8 failure capture.
- CI and toolchain pinning (needs a decision on where CI runs: QEMU boot
  tests take about a minute and need the firmware).

**Deferred research** (P2 to P5): see the checklist. None is needed for
v0.1.

**Hypotheses that did not hold up**
- "Stale handles can recover authority": no.
  - Program keys come from a counter that only goes up.
  - Thread ids are never reused (`process_table.rs:55-72`).
  - Talking points are never reused: at most 16, all made at boot
    (`programs.rs:311`).
  - A server can only hand out tickets for its own point (`call` adds
    `Talk { point, .. }` with the caller's own point).
- "Messages can be silently cut": no. `decode` refuses lengths over 1 KB
  before `copy_in`'s `min` (`requests.rs:210`, `requests.rs:223`).
- "Translations survive ownership changes":
  - On the Pi, `ttbr0` is reset to an empty table before kernel code runs
    (`user.s:89-94`), and the address-space number is flushed on drop,
    before its frames are freed and before the number is reused
    (`space.rs:412-425`).
  - On the PC there are no PCIDs and no global pages, so every switch of
    tables flushes.
  - Real-hardware confirmation of the Pi flush is still pending, as
    SECURITY.md already says.
- "Wipes may be optimized away": the input buffer wipes with atomic stores
  (`ring.rs`), and frame and heap wipes write through raw pointers inside
  the allocator. The memory scans find nothing in QEMU. Not proven for
  every compiler setting, but no evidence of a problem.
- "Test code can reach a release kernel": no. Every test feature implies
  `qemu-test`; the `qemu` module exists only with it and refuses to build
  without `debug_assertions` (`arch/*/qemu.rs:3-4`). Release builds also
  keep overflow checks on (`Cargo.toml`).

## 4. Execution proposal (waiting for approval)

Each step is separate, small, and undone by reverting one commit.

1. **Docs** (F1, F4, F5(c), F6): reword the B9b row; add the disk and heap
   notes; correct the heap comment. Check: `security_doc` test.
2. **Pi barrier** (F3): `arch::tables_changed()` before `enter_program` in
   the Pi's `run_program`. Check: all Pi boot tests. QEMU cannot show the
   difference; recorded as needing hardware.
3. **Audit** (F2):
   - Move the audit's logic into a plain function over a table reader in
     `paging.rs` (or a new module), with Mac tests for (a) to (e) and a
     missing page.
   - Call it from `Space::new` and after `grow`.
   - Mutation check: break `add_page` in a copy, at two levels, and see
     the audit fail.
   - Files: `space.rs`, `paging.rs`, tests. Undo: revert.
4. **Heap budget test** (F5(a)): a test-programs check that fills the
   bounds and reports the heap left.
5. **ARCHITECTURE.md** rewritten for the kernel, programs, tickets, IPC and
   both machines.
6. **Only if Raza decides:** CI, toolchain pin, license.

## 5. Checklist

Dispositions: Confirmed, Already addressed, Intentional limitation, Needs
verification, Not applicable, Deferred.

### P0.1 Memory isolation and ownership

| Item | Disposition | Evidence |
|---|---|---|
| Review space, paging, memory, frames together | Done | Sections F2, F3 |
| Audit checks exact per-space ownership | **Confirmed gap** | F2 (a) |
| Uniqueness, completeness, addresses, permissions | **Confirmed gap** (completeness only by count) | F2 (b), (c) |
| Unowned, duplicate, kernel, device frames; levels | Kernel and device frames rejected (pool check); others **confirmed gap** | F2 (a), (b), (d), (e) |
| Negative and mutation tests for the audit | **Missing**; proposed | F2, step 3 |
| Address-space numbers, reuse, TLB | Already addressed in code; real-hardware check pending (documented) | `space.rs:412-425`, `user.s:89-94`, SECURITY.md B5a gaps |
| Frame wiping on allocation and release | Already addressed | `frames.rs` (dirty/wiped states), `memory.rs:142-209`, memcheck and program checks |
| Partial failure and rollback | Intentional limitation (grow keeps pages; tables may stay), documented | `space.rs:229-251`, SECURITY.md B5a gaps |
| Stress create/destroy with accounting | Already addressed | Attack suite: "64 programs can run at once", "no memory is lost when programs end", `recycler` |
| Table writes visible before use (Pi) | **Confirmed** missing barrier; needs hardware | F3 |

### P0.2 Allocation failure and resource exhaustion

| Item | Disposition | Evidence |
|---|---|---|
| Paths from requests to kernel structures | Reviewed: request paths reserve fallibly | `programs.rs:254, 343, 368, 888`, `talk.rs:62, 84` |
| Infallible collections in the core | Confirmed present; bounded by the 256-process cap and tested | `memcheck.rs` `full_table` |
| Kernel OOM reachable from programs | Not reachable with today's limits; **no budget test** | F5 |
| Preallocated tables instead | Deferred (not needed at this size) | |
| Heap vs frame quotas, metadata cost | Partly documented; per-page cost undocumented | F5 |
| Exhaustion and recovery tests | Already addressed for memory limits, programs and printing; heap exhaustion not tested | Attack suite (`greedy`, `bomb`, `chatty`) |
| Failure midway in scheduler or IPC | Already addressed: `launch` undoes record and waiting entry; `talk::forget` on timeout | `programs.rs:383-393`, `programs.rs:801-811` |

### P0.3 Capabilities, IPC and lifecycle

| Item | Disposition | Evidence |
|---|---|---|
| Single authorization boundary reviewed | Done | `tickets.rs`, `programs.rs` `call`/`receive`/`reply`, `user/fs` |
| Capability semantics written down | Already addressed in DECISIONS (D66, D74 to D81, D87, D94) | Copy on pass-on; child, serve and keyboard never leave; no revocation (D74) |
| Revocation needed now | Intentional limitation: read-only files make it harmless (D74, D82); needed with writable files | SECURITY.md B6a gaps |
| Confused deputy (fs) | Already addressed: authority comes only from the kernel-stamped badge | `fs/main.rs:68-77`; but see F4 for crafted disks |
| Stale handle reuse | Not applicable: keys, thread ids and points never reused | Section 3 |
| Reply correlation, late answers, exits | Already addressed: call numbers (D106); answers dropped on timeout; server end answers `NoServer` | `talk.rs`, `programs.rs:801-811, 840-843` |
| Wake before block | Already addressed: remembered wake, cleared on exit | `threads.rs:194-213, 355-357` |
| Recursive termination, lending, partial spawn | Already addressed | `programs.rs:425-465, 383-393`; tested ("waiting for ever ends at once when its starter ends") |
| FAT confinement on malformed disks | Partly: loops, ranges and `..` handled; **cluster aliasing not**, undocumented | F4 |
| Trusted computing base | Listed below | |

**Trusted computing base**, as built:
- Firmware: the Pi's GPU firmware, the PC's UEFI, system management mode,
  and so on. Fully trusted, unverifiable (D38).
- The PC loader.
- The whole kernel: kernel threads share all kernel memory.
- The `fs` program, for folder confinement: it holds the whole-disk ticket
  and decides what each badge means.
- The shell, for which tickets each command gets and for being the only
  keyboard reader.
- The MMU, and on the PC SMEP/SMAP/NX.
- The build chain: rustc, cargo, the Homebrew QEMU and edk2 used by the
  tests, and `kernel/build.rs`, which builds the programs.
- Not yet in it: an IOMMU (B9c).

### P0.4 Security evidence and release hygiene

| Item | Disposition | Evidence |
|---|---|---|
| Claims stronger than tests | **Confirmed** (one row) | F1 |
| Doc test proves traceability only | Confirmed, as designed | F7 |
| Positive and denial tests, mutations | Already addressed per milestone (EXPERIMENTS.md); gaps recorded where a mutation went unnoticed | B9a and B9b mutation tables |
| Known gaps (Spectre, firmware, DMA, side channels) | Intentional limitations, documented | SECURITY.md |
| Unsafe and SAFETY notes | Already addressed: 95 blocks, all with notes (the one without is a declaration block); per-file counts pinned by tests; only hardware modules | `kernel_boot.rs` `no_new_unsafe_has_crept_in`, `only_the_hardware_modules_may_use_unsafe`; clippy `undocumented_unsafe_blocks = "deny"` |
| Release configuration | Already addressed: overflow checks on, no test code, short crash reports | `Cargo.toml`, `arch/*/qemu.rs`, `crash.rs` |
| Current test status | Run now: section 6 | |

### P1. B9c and v0.1

| Item | Disposition |
|---|---|
| B9c status | Not started; brief waiting for decisions (disk layout, IOMMU kind and interrupts, signing tools and key, programs from disk) |
| AHCI, IOMMU, interrupt remapping, Secure Boot | Deferred to B9c; the brief recommends blocking all device interrupts through the remapping table and polling the disk; no homemade cryptography (the brief recommends outside signing tools, build-time only) |
| Signed programs | Deferred (programs are built into the signed kernel; D96, D101) |
| Pi hardware checklist | Draft below |
| PC or VM checklist | Draft below |
| QEMU-only list | Draft below |
| Fuzzing | Needs decision (D102 still open). Best first targets: ELF loader, FAT reader, request decoder, partition table, the loader's kernel check and the handover check. All already build on the Mac |
| Flaky tests | F8 |
| CI | Not present; needs decision |
| ARCHITECTURE.md | Out of date (F9) |
| README against a fresh clone | Needs verification: not tried from a fresh clone this session. Prerequisites listed: rustup targets, QEMU with firmware |
| License | Needs Raza's decision; nothing done |
| Release checklist, changelog | Not yet; proposed with v0.1 gate below |

**Proposed v0.1 gate**
1. B9c done or explicitly deferred.
2. F1 fixed; F2 fixed or accepted in writing; F3 fixed.
3. The four commands in section 6 pass, plus both boot suites run on
   their own.
4. SECURITY.md consistent with tests; ARCHITECTURE.md current.
5. Hardware status stated as "QEMU only" until a Pi or a PC has run it.

**Pi 3 hardware checklist (draft)**
- [ ] Board revision and firmware files recorded.
- [ ] Boots from the card; serial at the expected speed.
- [ ] Timer tick rate measured against a stopwatch.
- [ ] Self-check passes (EL1, MMU on, WXN, interrupts, counters off).
- [ ] Attack suite passes.
- [ ] Stale-translation test: reuse an address-space number with the flush
  removed in a test build, and see it caught.
- [ ] F3: grow and run many programs; no spurious faults.
- [ ] SD card: real controller timing, clock speed, delays.
- [ ] Other cores parked.

**PC / VM checklist (draft)**
- [ ] CPU has NX, SMEP, SMAP, RDRAND. Record UMIP, CET, invariant TSC.
- [ ] UEFI boot from a disk image; screen size found; keyboard works or
  reported missing.
- [ ] Interrupt controller in classic mode (x2APIC refused).
- [ ] Timer calibration against wall time.
- [ ] Attack suite. Expect `flush_caches` to be refused (QEMU lets it
  through) and `call_hypervisor` to differ under KVM or VMware.
- [ ] B9c: disk through the IOMMU, rogue device blocked, Secure Boot
  refusing a tampered loader.

**What QEMU cannot validate** (from EXPERIMENTS.md and SECURITY.md)
- Stale translations after reuse.
- Table-walk ordering (F3).
- SD controller timing.
- Serial chip edge-interrupt behavior.
- `wbinvd`/`invd` refused at ring 3.
- Speculative execution (Meltdown and Spectre).
- `vmcall` under a real hypervisor.
- Cache and timing side channels.
- Real keyboards and screens.

### P2 to P5 (all deferred: not v0.1 requirements)

| Area | Note |
|---|---|
| Scheduler data structures, indexed heap | F6: O(log² n) with n ≤ 256; measure only if the cap grows |
| CFS vs EEVDF, context switch, syscall entry, IPC, VM, allocators, ticks, caches | Deferred. One real number exists: screen scrolling cost (EXPERIMENTS.md B9b, 220 ms to 31 ms) |
| Framebuffer | Already measured once in B9b, with input secrecy kept (D124) |
| P3 features (multicore, demand paging, writable FS, networking, user drivers, ...) | Deferred. A writable FS would make F4 and revocation real issues |
| P4 related systems (seL4 first) | Deferred; worth a short reading note before designing revocation |
| P5 accelerators and distribution | Deferred; PCIe and IOMMU work in B9c is the first prerequisite |

## 6. Test run (this session, commit `338e456`)

Commands as given in the brief: results below.

| Command | Result |
|---|---|
| `cargo fmt --check` | Pass |
| `cargo test --workspace` (first run) | 27 of 28 Pi boot tests passed. The Pi attack suite failed once (F8). Cargo then stopped, so the PC boot tests, real processes, scheduling, security doc and shell line suites did not run in that invocation |
| Rerun of the Pi attack suite alone | Pass, 3 of 3 |
| Rerun of the whole Pi boot suite | 28 of 28, twice |
| The suites skipped above, run together | PC boot 23 of 23, real processes 12, scheduling 12, security doc 2, shell line 11: all pass |
| Unit tests in the same `--workspace` run | Kernel 86, loader 6, core 86, disk reader 11, host 14: all pass |
| `cargo build -p minios-core -p kernel --target aarch64-unknown-none-softfloat` | Pass |
| `cargo build -p kernel --target x86_64-unknown-none` | Pass |
| Leftover QEMU or worker processes | None |

**Totals:** 291 tests, every one passed in at least one run this session.
One failed once under the full run (F8). Not run: a fresh clone, any
real hardware, any VM other than QEMU.
