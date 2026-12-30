# Source after env.sh. Keep build-machine paths out of the released binary.
# CARGO_ENCODED_RUSTFLAGS preserves paths that contain spaces or Unicode.
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build/home${sep}--remap-path-prefix=$PWD=/build/SayHand"
export CARGO_PROFILE_RELEASE_STRIP=none
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/build/home"
export CXXFLAGS="${CXXFLAGS:-} -ffile-prefix-map=$HOME=/build/home"
