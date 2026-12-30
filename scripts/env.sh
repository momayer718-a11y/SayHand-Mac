# Source from repository root. No changes to shell profiles or the system SDK.
set -eu
export MACOSX_DEPLOYMENT_TARGET=14.0
export CMAKE_POLICY_VERSION_MINIMUM=3.5
export PATH="$PWD/.build/tools/bin:$PATH"
if ! command -v cargo >/dev/null && [ -d "$HOME/.rustup/toolchains/1.100.1-aarch64-apple-darwin/bin" ]; then
    export PATH="$HOME/.rustup/toolchains/1.100.1-aarch64-apple-darwin/bin:$PATH"
fi
# Some standalone rustup toolchains do not resolve libLLVM.dylib in rust-objcopy.
# Expose only this toolchain's libraries for local compilation.
if command -v rustc >/dev/null; then
    rustlibs="$(rustc --print sysroot)/lib"
    if [[ -f "$rustlibs/libLLVM.dylib" ]]; then
        export DYLD_FALLBACK_LIBRARY_PATH="$rustlibs:${DYLD_FALLBACK_LIBRARY_PATH:-/usr/local/lib:/usr/lib}"
    fi
fi
