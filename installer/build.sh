#!/usr/bin/env bash
# wictop installer.
#   installer/build.sh                 build wictop (release), then wictop-setup.exe (payload = that exe)
#   installer/build.sh <cargo args>     run cargo in the installer crate (e.g. test --release, clippy ...)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(dirname "$here")"
[ -e "$root/.toolchain/result" ] || { mkdir -p "$root/.toolchain"; (cd "$root" && nix build --impure -f toolchain.nix -o .toolchain/result); }
tc="$root/.toolchain/result"
export PATH="$tc/bin:$PATH"
export CARGO_BUILD_TARGET=x86_64-pc-windows-gnu
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-L native=$tc/pthreads/lib"
cd "$here"
if [ $# -gt 0 ]; then exec cargo "$@"; fi
"$root/build.sh" build --release
export WICTOP_EXE="$root/target/x86_64-pc-windows-gnu/release/wictop.exe"
cargo build --release
echo "installer/target/x86_64-pc-windows-gnu/release/wictop-setup.exe"
