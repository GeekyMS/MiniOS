#!/bin/sh
# Boots a PC kernel in QEMU's PC, through our UEFI loader (D111). Called by
# `cargo pc` with the kernel file. Ctrl-C goes to MiniOS; Ctrl-A then X
# leaves QEMU. MINIOS_CPU picks QEMU's processor (default: max).
# MINIOS_SCREEN=1 opens QEMU's window: the PC's screen and keyboard (B9b).
# The PC has an Intel IOMMU, without which its disk stays off (D114, B9c).
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
kernel=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
# Its own build folder, so it does not wait on the kernel's build.
MINIOS_KERNEL="$kernel" CARGO_TARGET_DIR="$root/target/pc-loader" cargo build -q \
    --manifest-path "$root/Cargo.toml" -p loader --target x86_64-unknown-uefi
# The PC's disk (D126): the loader in the boot partition, where UEFI looks
# for one, and the demo files in MiniOS's partition.
disk="$kernel.img"
cargo run -q --manifest-path "$root/Cargo.toml" -p minios-fat --features make --bin make-pc-disk -- \
    "$root/target/pc-loader/x86_64-unknown-uefi/debug/loader.efi" "$disk"
firmware=$(dirname "$(command -v qemu-system-x86_64)")/../share/qemu/edk2-x86_64-code.fd
serial="-chardev stdio,id=serial,signal=off,mux=on -serial chardev:serial"
display=none
if [ "${MINIOS_SCREEN:-}" = 1 ]; then display=default; fi
exec qemu-system-x86_64 -M q35 -cpu "${MINIOS_CPU:-max}" -m 1G \
    -display $display -monitor none $serial -net none \
    -device intel-iommu,intremap=on,eim=off \
    -drive "if=pflash,format=raw,readonly=on,file=$firmware" \
    -drive "format=raw,snapshot=on,file=$disk"
