#!/bin/sh
# Boots a kernel ELF in QEMU. Called by `cargo kernel`. Ctrl-C goes to
# MiniOS (it stops the running command); Ctrl-A then X leaves QEMU.
# MINIOS_MACHINE=raspi4b (with --features pi4) selects the Pi 4.
# On the Pi 3 the demo SD card goes in the slot (B6b). MINIOS_CARD=<image>
# uses another card image, MINIOS_CARD=none leaves the slot empty.
set -eu
# WHY: QEMU's own default turns Ctrl-C into "quit QEMU".
serial="-chardev stdio,id=serial,signal=off,mux=on -serial chardev:serial"
objcopy=$(ls "$(rustc --print sysroot)"/lib/rustlib/*/bin/llvm-objcopy)
"$objcopy" -O binary "$1" "$1.img"
machine=${MINIOS_MACHINE:-raspi3b}
card=${MINIOS_CARD:-}
if [ "$machine" = raspi3b ] && [ -z "$card" ]; then
    card="$1.card"
    root=$(cd "$(dirname "$0")/.." && pwd)
    # Its own build folder, so it does not wait on the kernel's build.
    CARGO_TARGET_DIR="$root/target/card-tool" cargo run -q \
        --manifest-path "$root/Cargo.toml" -p minios-fat --features make \
        --bin make-card -- "$card"
fi
# The raw image, not the ELF, is what a real Pi loads.
if [ "$machine" = raspi3b ] && [ "$card" != none ]; then
    exec qemu-system-aarch64 -M "$machine" -kernel "$1.img" \
        -display none -monitor none $serial \
        -drive "if=sd,format=raw,file=$card"
fi
exec qemu-system-aarch64 -M "$machine" -kernel "$1.img" \
    -display none -monitor none $serial
