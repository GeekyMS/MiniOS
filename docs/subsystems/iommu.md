# IOMMU and DMA

## Purpose

On a PC, any device that can copy memory by itself (DMA) could read or
overwrite the kernel, whatever the page tables say. MiniOS therefore
treats every device as untrusted and turns on the one device it needs, the
disk, only behind an Intel IOMMU (VT-d) that confines it to two pages
(D114, D131). The IOMMU's interrupt filter also checks where interrupts
come from, so a device cannot fake one (D132). Without an IOMMU, the disk
stays off.

## Source

| File | Contents |
|---|---|
| [`kernel/src/acpi.rs`](../../kernel/src/acpi.rs) | Finds and parses the DMAR table: IOMMU units and the devices each watches (pure; Mac-tested) |
| [`kernel/src/vtd_format.rs`](../../kernel/src/vtd_format.rs) | VT-d table entries, bit by bit (pure; Mac-tested) |
| [`kernel/src/board/pc/vtd.rs`](../../kernel/src/board/pc/vtd.rs) | Starting one IOMMU unit: tables, invalidation queue, interrupt filter, translation |
| [`kernel/src/board/pc/pci.rs`](../../kernel/src/board/pc/pci.rs) | PCI scan; switching each device's bus mastering off |
| [`kernel/src/board/pc/storage.rs`](../../kernel/src/board/pc/storage.rs) | The order of operations, and the policy |
| [`kernel/src/board/pc/interrupts.rs`](../../kernel/src/board/pc/interrupts.rs) | I/O APIC entries in filter (remappable) format |
| [`kernel/src/board/pc/dma_attack.rs`](../../kernel/src/board/pc/dma_attack.rs) | Test builds: a hostile device attacking the IOMMU |

## Design

### Order of operations

`board::pc::storage::start` runs once, when the kernel first needs the
disk:

```mermaid
flowchart TB
    A["find the DMAR via RSDP → XSDT<br/>(tables mapped read-only, checked)"] -->|none| OFF["disk stays off:<br/>'no IOMMU, so the disk stays off (D114)'"]
    A --> B["scan PCI segment 0:<br/>switch every device's bus mastering off,<br/>its interrupts off"]
    B --> C["find the AHCI controller;<br/>every device must be watched by some unit"]
    C -->|unwatched device| OFF2["disk stays off"]
    C --> D["for each IOMMU unit:<br/>tables with every device blocked<br/>(only the disk mapped, if this unit watches it);<br/>queue, interrupt filter, translation on"]
    D --> E["route the keyboard and serial lines<br/>through the filter"]
    E --> F["switch the disk's bus mastering back on;<br/>start AHCI"]
```

Any doubt keeps the disk off: no DMAR, a damaged table, a device no unit
watches, a unit the firmware left with its queue or filter on, a unit
lacking the queue or filter capabilities.

### The firmware's tables

The loader passes the RSDP address and the memory ranges where the
firmware keeps its ACPI tables (D130). The kernel maps those ranges
read-only and parses only what it needs: RSDP → XSDT → DMAR. Every table
must lie inside the listed memory and pass its signature, length and
checksum checks; every structure is bounded, with limits of 8 units, 32
device scopes and 4 path steps. The DMAR says which unit watches which
device (explicit device scopes, or "everything else" for an
`INCLUDE_PCI_ALL` unit), which unit handles the I/O APIC, and whether the
firmware promises to have kept DMA protection on while it ran
(`DMA_CTRL_PLATFORM_OPT_IN`). QEMU's does not, and the kernel says so.

### Translation

Each unit gets a root table, context tables and, for the disk only,
second-level page tables of three or four levels, as the unit supports.
All of them live in kernel frames that no device is given, and are never
freed. A device with no context entry has no translation at all: every
access it makes is blocked and recorded as a fault.

The disk's domain maps exactly two pages:

| Device address | Kernel frame | Use |
|---|---|---|
| `0x1000` | mailbox | AHCI command list, received FIS, command table |
| `0x2000` | buffer | One 512-byte block |

Neither address is the frame's real one. If the IOMMU does not snoop the
processor's caches (`ECAP.C` clear), the kernel writes its tables back
with `clflush` before telling the IOMMU about them. Invalidation is done
with the unit's queue (with a fence-and-wait descriptor) once it is on, and
with registers before.

### The interrupt filter

Interrupt remapping is on, with only two entries: the serial port and the
keyboard, each requiring that the interrupt come from the I/O APIC
(source-ID check). Compatibility-format interrupts are refused. Every
other device's interrupts are already off at the device, and any
interrupt naming another entry is blocked and recorded. The two input
lines are flood-limited (see [Interrupts and time](interrupts-and-time.md)).

## Invariants

- No device may copy memory until every IOMMU unit is on.
- Only the disk has a translation, and it covers two pages.
- The IOMMU's own tables are in memory no device can reach.
- Only the I/O APIC's two lines are let through the filter.

## Failure modes

| Failure | Result |
|---|---|
| No IOMMU, damaged DMAR, unwatched device, unit in an unexpected state | Disk off, reason printed, everything else works |
| A device copies outside what it was given | Blocked by the IOMMU and recorded; the kernel carries on |
| A device sends an interrupt the filter does not allow | Blocked and recorded |

## Security

Attack E4c and the B9c section of [SECURITY.md](../../SECURITY.md), with
its gaps.

## Tests

`acpi` tests (`the_iommu_table_is_found_and_read`, `which_unit_watches_a_device`,
`damaged_firmware_tables_are_refused`, `damaged_iommu_tables_are_refused`,
`randomly_damaged_firmware_tables_never_crash_the_reader`); `vtd_format`
tests; in QEMU, the DMA attacks inside
`hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on`: QEMU's
`edu` device, switched back on as a hostile device would be, tries to
write and read a kernel frame holding a secret, and to fake interrupts;
the real disk is aimed at a kernel frame. All are blocked and recorded.
`ctrl_c_stops_a_command_on_a_pc_and_commands_cannot_reach_the_keyboard`
boots without an IOMMU and checks the disk stays off.

## Limitations

These are listed in full, with their consequences, in SECURITY.md's B9c
gaps:

- **Before the IOMMU is on**, while the firmware and loader run, devices
  are not confined (D131, a to-do).
- **Two filter checks cannot be tried in QEMU**: its IOMMU lets
  compatibility-format interrupts through, and skips the source check for
  plain memory writes.
- **Intel only**; AMD's IOMMU is a to-do (D127).
- **RMRRs are ignored**: memory the firmware reserves for devices is not
  mapped, which may stop a firmware-emulated keyboard on real hardware.
- Only PCI segment 0 is scanned; bridges keep bus mastering on.
- An unwatched device is tested on the Mac only: QEMU's IOMMU watches
  every device.
- Whether QEMU's IOMMU snoops caches was not checked, so the `clflush`
  path may be untested.

## Decisions

D38, D114, D127, D130 to D133.
