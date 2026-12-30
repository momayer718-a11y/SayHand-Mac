#!/bin/bash
# Optional cross-check of the common Rust core, without changing rustup targets.
# Requires an unpacked llvm-mingw and the Windows GNU standard library matching rustc.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/env.sh
unset MACOSX_DEPLOYMENT_TARGET OPENAI_API_KEY DEEPSEEK_API_KEY
cross="${SAYHAND_CROSS_DIR:-$PWD/.build/cross}"
target=x86_64-pc-windows-gnu
triple=x86_64-w64-mingw32
sysroot="${WINDOWS_SYSROOT:-$cross/rust-std/rust-std-$target}"
mingw="${LLVM_MINGW:-$cross/llvm-mingw}"
if [[ ! -d "$sysroot/lib/rustlib/$target/lib" || ! -x "$mingw/bin/$triple-gcc" ]]; then
    echo "Expected Windows std under $sysroot and llvm-mingw under $mingw" >&2
    exit 2
fi
mkdir -p "$cross"
export PATH="$mingw/bin:$PATH"
export CARGO_ENCODED_RUSTFLAGS="--sysroot=$sysroot"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$triple-gcc"
export CC_x86_64_pc_windows_gnu="$triple-gcc" CXX_x86_64_pc_windows_gnu="$triple-g++"
export AR_x86_64_pc_windows_gnu="$triple-ar" WINDRES="$triple-windres"
export CARGO_TARGET_DIR="$cross/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
# cargo check has no distributable executable to strip. Standalone Rust
# installations on macOS can lack the rpath needed by rust-objcopy.
export CARGO_PROFILE_DEV_STRIP=none
export CMAKE_TOOLCHAIN_FILE_x86_64_pc_windows_gnu="$cross/toolchain.cmake"
cat >"$CMAKE_TOOLCHAIN_FILE_x86_64_pc_windows_gnu" <<EOF
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR AMD64)
set(CMAKE_C_COMPILER $triple-gcc)
set(CMAKE_CXX_COMPILER $triple-g++)
set(CMAKE_RC_COMPILER $triple-windres)
set(CMAKE_AR "$mingw/bin/$triple-ar")
set(CMAKE_RANLIB "$mingw/bin/$triple-ranlib")
EOF
python3 -B scripts/build-fingerprint.py >"$cross/build-inputs.sha256"
rustc -V
"$triple-gcc" --version
nice -n 12 cargo check --config 'profile.dev.package."*".opt-level=0' --locked --target "$target" --all-targets -j 1
cmp "$cross/build-inputs.sha256" <(python3 -B scripts/build-fingerprint.py)
if [[ -n "${1:-}" ]]; then cp "$cross/build-inputs.sha256" "$1"; fi
echo "cargo check OK $target --all-targets"
