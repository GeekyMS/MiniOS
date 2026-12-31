#!/bin/sh
# Sets up the build-time tools for Secure Boot (D128): `osslsigncode`, which
# signs the loader, from Homebrew, and `virt-fw-vars`, which enrolls the test
# key in QEMU's firmware settings, in a Python environment of its own under
# target/. Neither ends up in MiniOS.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
tools="$root/target/secure-boot-tools"
command -v osslsigncode >/dev/null || brew install osslsigncode
if [ ! -x "$tools/bin/virt-fw-vars" ]; then
    python3 -m venv "$tools"
    # WHY: its `crypt_r` dependency does not build on this Mac, and only
    # its password helpers use it, which enrolling a key does not.
    "$tools/bin/pip" install -q --no-deps virt-firmware
    "$tools/bin/pip" install -q cryptography pefile pyyaml requests
fi
echo "Secure Boot tools ready: $(command -v osslsigncode), $tools/bin/virt-fw-vars"
