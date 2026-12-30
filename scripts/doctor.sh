#!/bin/bash
# Read-only preflight. No downloads, privacy prompts, account or network checks.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/env.sh
[[ "$(uname -s)" == Darwin && "$(uname -m)" == arm64 ]] || {
    echo 'Run on Apple Silicon macOS in a native terminal.' >&2
    exit 1
}
missing=0
for tool in xcrun cargo rustc cmake python3 sips iconutil hdiutil codesign plutil ditto shasum lipo otool; do
    if ! command -v "$tool" >/dev/null; then
        echo "Missing: $tool" >&2
        missing=1
    fi
done
[[ "$missing" == 0 ]] || { echo 'See README-macOS.md for local setup.' >&2; exit 1; }
printf 'macOS %s (%s), minimum deployment %s\n' "$(sw_vers -productVersion)" "$(uname -m)" "$MACOSX_DEPLOYMENT_TARGET"
printf 'SDK %s\n' "$(xcrun --show-sdk-version)"
xcrun swiftc --version
xcrun clang --version | sed -n '1p'
rustc --version
cargo --version
cmake --version | sed -n '1p'
python3 --version
python3 - "$(xcrun --show-sdk-version)" "$(rustc --version)" <<'PY'
import re,sys
if sys.version_info < (3,9): raise SystemExit("Requires Python 3.9 or later")
if int(sys.argv[1].split(".")[0]) < 14: raise SystemExit("Requires macOS 14 SDK or later")
if tuple(map(int,re.findall(r'\d+', sys.argv[2])[:2])) < (1,89):
    raise SystemExit("Use Rust 1.100.1 or a compatible recent toolchain with File::try_lock")
PY
rustc -vV | grep '^host: aarch64-apple-darwin$' >/dev/null || { echo "Wrong host toolchain" >&2;exit 1; }
for file in macos/Info.plist macos/SayHand.entitlements macos/*.lproj/InfoPlist.strings; do plutil -lint "$file"; done
if cargo metadata --format-version 1 --locked --offline --filter-platform aarch64-apple-darwin >/dev/null 2>&1; then
    echo 'Locked dependency cache ready'
else
    echo 'Locked dependencies not available offline yet. Run cargo fetch --locked --target aarch64-apple-darwin before an offline build.'
fi
if [[ -f dist/SayHand.app/Contents/MacOS/sayhand ]]; then
    (cd dist && shasum -a 256 -c SHA256SUMS)
    codesign --verify --deep --strict dist/SayHand.app
    xcrun vtool -show-build dist/SayHand.app/Contents/MacOS/sayhand | grep -E 'platform|minos|sdk'
fi
echo 'Preflight OK'
