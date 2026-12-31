#!/bin/sh
# Checks that MiniOS's release builds are reproducible (D135): builds the
# committed source twice, in two fresh clones at different paths, and fails
# unless the shipped files are byte-for-byte identical.
#
#   kernel/check-reproducible.sh <new folder>
#
# The folder must not exist yet; it is created and left in place for
# inspection. Nothing is deleted. Uncommitted changes are not included:
# the clones are of the current commit.
set -eu

if [ $# -ne 1 ]; then
    echo "usage: $0 <new folder>" >&2
    exit 2
fi
if [ -e "$1" ]; then
    echo "$1 already exists; give a new folder" >&2
    exit 2
fi

repo=$(cd "$(dirname "$0")/.." && pwd)
commit=$(git -C "$repo" rev-parse HEAD)
mkdir -p "$1"
work=$(cd "$1" && pwd)
# WHY: different depths and a space, so any path that leaks into a build
# shows up as a difference.
first="$work/a"
second="$work/b/with space/deeper"

build() {
    git clone -q --no-checkout "$repo" "$1"
    git -C "$1" checkout -q "$commit"
    (
        cd "$1"
        cargo build -q --locked --release -p kernel --target aarch64-unknown-none-softfloat
        cargo build -q --locked --release -p kernel --target x86_64-unknown-none
        MINIOS_KERNEL="$PWD/target/x86_64-unknown-none/release/kernel" \
            cargo build -q --locked --release -p loader --target x86_64-unknown-uefi
        objcopy=$(ls "$(rustc --print sysroot)"/lib/rustlib/*/bin/llvm-objcopy)
        "$objcopy" -O binary target/aarch64-unknown-none-softfloat/release/kernel \
            target/pi-kernel.img
        shasum -a 256 \
            target/aarch64-unknown-none-softfloat/release/kernel \
            target/pi-kernel.img \
            target/x86_64-unknown-none/release/kernel \
            target/x86_64-unknown-uefi/release/loader.efi
    )
}

echo "Building commit $commit twice, in $work"
build "$first" > "$work/a.sha256"
build "$second" > "$work/b.sha256"

if cmp -s "$work/a.sha256" "$work/b.sha256"; then
    echo "Reproducible: both builds match."
    cat "$work/a.sha256"
else
    echo "NOT reproducible: the builds differ." >&2
    diff "$work/a.sha256" "$work/b.sha256" >&2 || true
    exit 1
fi
