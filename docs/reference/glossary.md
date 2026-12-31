# Glossary

MiniOS uses plain names for its own concepts, in the documentation and in
the code. This table gives the standard term each corresponds to, and
where the concept is explained.

## MiniOS terms

| MiniOS term | Standard term | Meaning | Explained in |
|---|---|---|---|
| **ticket** | capability | An unforgeable permission, held in a kernel-kept list and named by the program by its number (0–15) | [Tickets](../subsystems/tickets.md) |
| **request** | system call | What a program asks the kernel for, by number, through `svc #0` or `int 0x80` | [Requests](requests.md) |
| **refusal** | error return | A negative answer to a request; the program goes on | [Requests](requests.md#refusals) |
| **talking point** | IPC endpoint | Where messages are sent; served by one program | [Messages and files](../subsystems/ipc-and-files.md) |
| **badge** | badge (as in seL4) | A number the server puts in a Talk ticket; the kernel stamps it on every message through that ticket | [Messages and files](../subsystems/ipc-and-files.md) |
| **starter** | parent process | The program that started another | [Programs](../subsystems/programs.md) |
| **child ticket** | process handle | The ticket a starter gets for a program it started | [Tickets](../subsystems/tickets.md) |
| **the window** | temporary kernel mapping | The single page through which the kernel copies to and from one program at a time (a software stand-in for PAN) | [Memory](../subsystems/memory.md) |
| **the door** | trampoline (KPTI) | The only kernel code and data mapped while a program runs on the PC | [Memory](../subsystems/memory.md) |
| **extra memory** | heap area | A program's growable memory, added with `Grow` | [Memory](../subsystems/memory.md) |
| **memory limit** | memory quota | All a program may use, page tables included; lent from its starter | [Programs](../subsystems/programs.md) |
| **printing allowance** | rate limit (token bucket) | How much a program may print at once and per second | [Console and input](../subsystems/console-and-input.md) |
| **the keeper** | supervisor | Restarts the shell when it ends, within a limit | [Shell](../subsystems/shell.md) |
| **memory disk** | RAM disk | A FAT32 image built into the kernel (`mem:`) | [Storage](../subsystems/storage.md) |
| **data section** | data partition | The one part of a disk programs may read | [Storage](../subsystems/storage.md) |
| **handover** | boot information | What the PC's loader passes the kernel | [Boot](../subsystems/boot.md) |
| **interrupt filter** | interrupt remapping | The IOMMU's check of where each interrupt comes from | [IOMMU and DMA](../subsystems/iommu.md) |
| **flood** | interrupt storm | A line interrupting more than 64 times in one tick | [Interrupts and time](../subsystems/interrupts-and-time.md) |

## Project terms

| Term | Meaning |
|---|---|
| **B0 … B9c** | Milestones of the kernel's development; see the table in [SECURITY.md](../../SECURITY.md#milestones) and [PLAN.md](../../PLAN.md) |
| **D1 … D134** | Entries in [DECISIONS.md](../../DECISIONS.md) |
| **A1, C2, E4c …** | Attack rows in [SECURITY.md](../../SECURITY.md) |
| **Part 1** | MiniOS as a macOS program: the scheduler core and its Mac drivers, before the kernel existed |
| **core** | `minios-core`, the scheduler shared by the Mac version and the kernel |
| **driver** | Code that feeds the core time and events: the Mac simulator, the Mac real-process driver, or the kernel's threads |
| **hostile program** | A test program in `user/attacks` (or built into the kernel) that attacks a defense |

## Hardware and standard terms used throughout

| Term | Meaning |
|---|---|
| EL0, EL1, EL2 | AArch64 exception levels: user, kernel, hypervisor |
| ring 0, ring 3 | x86-64 privilege levels: kernel, user |
| W^X | No memory is both writable and executable |
| NX, SMEP, SMAP | x86-64: non-executable pages; kernel may not execute / access user pages |
| PAN, PXN | AArch64: kernel may not access / execute user pages. The Pi 3 has PXN but not PAN |
| ASLR | Randomized program layout |
| IOMMU, VT-d, DMAR | Hardware that limits device memory access; Intel's version; its ACPI table |
| DMA | A device copying memory without the processor |
| AHCI, SATA | The PC disk controller interface and disk |
| GPT, MBR | Partition table formats (PC disk, Pi SD card) |
| UEFI, edk2 | PC firmware interface; the firmware QEMU uses |
