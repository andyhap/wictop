#!/usr/bin/env bash
# Pemakaian: ./build.sh [perintah cargo...]   (bawaan: build --release)
set -euo pipefail
cd "$(dirname "$0")"
[ -e .toolchain/result ] || { mkdir -p .toolchain; nix build --impure -f toolchain.nix -o .toolchain/result; }
tc="$PWD/.toolchain/result"
export PATH="$tc/bin:$PATH"
export CARGO_BUILD_TARGET=x86_64-pc-windows-gnu
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-L native=$tc/pthreads/lib"
[ $# -gt 0 ] || set -- build --release
exec cargo "$@"
