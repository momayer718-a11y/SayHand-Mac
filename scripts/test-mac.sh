#!/bin/bash
# Run the Rust/macOS tests in a private configuration. No model account needed.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/env.sh
source scripts/release-env.sh
unset OPENAI_API_KEY DEEPSEEK_API_KEY
out="${1:-$PWD/.build/tests-$(date -u +'%Y%m%d-%H%M%S')}"
mkdir -p "$out"
export SAYHAND_HOME="$out/user" SAYHAND_AUDIO_FILES_ONLY=1
mkdir -p "$SAYHAND_HOME"
python3 -B scripts/build-fingerprint.py > "$out/build-inputs.sha256"
echo "Testing in $out"
result=0
# Lower the priority of the compiler, but don't starve the timing-sensitive
# test thread. Keep all cases, their original thresholds, and serial execution.
flags=(--locked --release --all-targets -j "${CARGO_BUILD_JOBS:-1}")
nice -n 4 cargo test "${flags[@]}" --no-run >"$out/build.log" 2>&1 || {
    tail -12 "$out/build.log" >&2; exit 1
}
cargo test "${flags[@]}" -- --test-threads=1 >"$out/tests.log" 2>&1 || result=$?
grep -E '^error|panicked at|test result:' "$out/tests.log" | tail -16 || true
testbin="$(sed -En 's/^.*Running unittests src\/main.rs \(([^)]*)\).*$/\1/p' "$out/tests.log" | head -1)"
[[ -n "$testbin" && -x "$testbin" ]] || { tail -12 "$out/tests.log" >&2; exit 1; }
"$testbin" --list >"$out/discovered.txt"
"$testbin" --ignored --list >"$out/ignored.txt"
shasum -a 256 "$testbin" >"$out/test-program.sha256"
# These two long cases use the local fixture and synthetic frames.
"$testbin" --ignored --test-threads=1 >"$out/ignored.log" 2>&1 || result=$?
grep -E 'panicked at|test result:' "$out/ignored.log" |tail -10 || true
cmp "$out/build-inputs.sha256" <(python3 -B scripts/build-fingerprint.py)
if [[ $result == 0 ]]; then python3 -B scripts/verify-actions.py "$out"; fi
exit "$result"
