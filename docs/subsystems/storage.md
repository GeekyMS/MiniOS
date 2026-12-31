# Storage

## Purpose

Storage gives programs block-level, read-only access to disks, through
Disk tickets. Each disk exposes only one section, its *data section*,
and block numbers count from the start of that section, so nothing else
on the disk (boot files, the loader, other partitions) can even be named.
The kernel parses only the partition table; the file system inside the
section is parsed by the file system program (see
[Messages and files](ipc-and-files.md)).

## Source

| File | Contents |
|---|---|
| [`kernel/src/disk.rs`](../../kernel/src/disk.rs) | The disks, `ReadBlock`'s back end, one reader at a time |
| [`kernel/src/partition.rs`](../../kernel/src/partition.rs) | MBR (Pi) and GPT (PC) parsing, treating the table as hostile (pure; Mac-tested) |
| [`kernel/src/sd.rs`](../../kernel/src/sd.rs) | Pi: the SD card driver, without `unsafe` (pure logic over a register interface; Mac-tested against a fake card) |
| [`kernel/src/board/pi/emmc.rs`](../../kernel/src/board/pi/emmc.rs) | Pi: the EMMC controller's registers and pin routing |
| [`kernel/src/board/pc/ahci.rs`](../../kernel/src/board/pc/ahci.rs) | PC: the AHCI SATA driver |
| [`kernel/src/board/pc/storage.rs`](../../kernel/src/board/pc/storage.rs) | PC: turns the disk on, only behind the IOMMU (see [IOMMU and DMA](iommu.md)) |

## Design

### Disks

| Disk | Number | Shell name | Pi 3 | PC |
|---|---|---|---|---|
| Memory disk | 0 | `mem:` | 1 MB FAT32 image built into the kernel (D83) | same |
| The machine's disk | 1 | `card:` | SD card, second MBR partition (D90) | SATA disk, the MiniOS GPT partition (D126) |

The PC's disk is still called `card:` in the shell and "the SD card" in
its help text: a leftover from the Pi, to be renamed.

`disk::read` serves one block at a time. The machine's disk has one driver
instance, taken by one reader at a time; others give way until it is free.
There is no block cache in the kernel (D93).

### Finding the data section

**Pi (MBR, D90).** Block 0 must end in `55 AA`; each entry's flag byte
must be 0 or 0x80; the second entry is the data section and must be FAT32
(type `0x0b` or `0x0c`), lie inside the card without covering block 0, and
overlap no other entry.

**PC (GPT, D126).** The protective MBR, the header (signature, revision,
size, its own location, usable range) and both CRC32 checksums (header and
entry table) are checked. Exactly one partition must have MiniOS's type
GUID (`4ACDF21C-D4F6-46EF-B3E0-BAE462A666AD`); it must lie within the
usable blocks and overlap no other partition. The backup table is not
read: a damaged primary is refused, not repaired.

Both parsers take the disk's contents as untrusted input and are tested
with each kind of damage and thousands of randomly damaged tables.

### Pi: SD card driver

The Pi 3's standard SD host controller (EMMC), polled, with no DMA (D84,
D92):

- Modern cards only (SDHC and SDXC, block-addressed); older cards are
  refused, which keeps one code path (D93).
- Every answer from the card is checked before use.
- Every wait polls the controller, gives way to other threads between
  polls, and gives up after a time limit, so a silent or stuck card cannot
  hang the kernel (D91).
- 1-bit bus at up to 25 MHz; no retries. Set up once, at boot.

The driver reaches registers through a `Host` interface, so the same code
is tested on the Mac against a fake card that goes silent, stays busy,
reports errors or answers garbage.

### PC: AHCI driver

A polled SATA driver for the first SATA disk on the first AHCI controller
(D113, D127), read-only (D129):

- It is started only by `board::pc::storage`, after the IOMMU is on with
  every other device blocked.
- The disk sees exactly two pages, its mailbox and its buffer, at the
  device addresses `0x1000` and `0x2000`, which are not where they really
  are (D131).
- Its interrupts are off; every command is polled with a 1 s limit.
- Before each read the buffer is wiped; after it, the controller's error
  bits are checked and the byte count it reports must be exactly 512.
  Data is copied out of the buffer before anything looks at it.
- `IDENTIFY` gives the disk's size; reads use `READ DMA EXT`.

## Invariants

- A program can name only blocks inside its disk's data section.
- The kernel never interprets the file system inside a section.
- On the PC, the disk is never allowed to copy memory before the IOMMU
  confines it.

## Failure modes

| Failure | Result |
|---|---|
| No card, old card, no SATA disk, no IOMMU | The disk is not used; the kernel says why (`SD card: not used: no card found`, `disk: not used: no IOMMU, so the disk stays off (D114)`); `mem:` still works |
| Damaged partition table | The disk is not used; the reason is printed |
| A read fails or times out | `ReadBlock` is refused with `DiskFailed`; the caller goes on |
| A block past the section's end | `TooBig` |

## Security

Attack D-2b (malicious or broken SD card), D-2 (malicious image), E4c
(DMA); the B6b and B9c sections of [SECURITY.md](../../SECURITY.md).

## Tests

`partition` tests (`broken_gpt_tables_are_refused`,
`damaged_gpt_tables_never_give_a_partition_outside_the_disk`,
`the_minios_partition_is_found_on_a_good_disk`, and the MBR tests); `sd`
tests (`a_controller_answering_garbage_never_hangs_or_crashes` and
others); `the_sd_card_is_read_and_bad_cards_change_nothing_else`; the
`block_attacks` hostile program; the PC boot test's disk lines.

## Limitations

- Read-only everywhere (D82, D129).
- Real SD cards and real SATA disks have not been tried.
- No block cache; one read at a time.
- The PC's disk is named `card:`.

## Decisions

D82 to D84, D89 to D93, D113, D126, D127, D129, D131.
