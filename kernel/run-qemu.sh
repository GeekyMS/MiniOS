#!/bin/sh
# Boots a kernel ELF in QEMU. Called by `cargo kernel`.
# MINIOS_MACHINE=raspi4b (with --features pi4) selects the Pi 4.
set -eu
objcopy=$(ls "$(rustc --print sysroot)"/lib/rustlib/*/bin/llvm-objcopy)
"$objcopy" -O binary "$1" "$1.img"
# The raw image, not the ELF, is what a real Pi loads.
exec qemu-system-aarch64 -M "${MINIOS_MACHINE:-raspi3b}" -kernel "$1.img" \
    -display none -monitor none -serial stdio
