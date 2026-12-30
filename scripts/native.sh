#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:?output directory}"
mkdir -p "$out" .build
swift="$(xcrun -f swiftc)"
sdk="$(xcrun --show-sdk-path)"
toolchain="$(cd "$(dirname "$swift")/.." && pwd)"
args=(-target arm64-apple-macosx14.0 -sdk "$sdk" -module-cache-path "$PWD/.build/swift-modules" -swift-version 5)
# Some upgraded Command Line Tools leave two copies of the very same module.
# Only hide the redundant map for this process. Never touch files in the SDK.
inc="$toolchain/include/swift"
if grep -qs 'module SwiftBridging' "$inc/module.modulemap" && grep -qs 'module SwiftBridging' "$inc/bridging.modulemap"; then
    : > "$out/empty.map"
    /usr/bin/python3 - "$inc" "$out" <<'PY'
from pathlib import Path
import sys,json
inc,root = map(lambda p:Path(p).resolve(),sys.argv[1:])
(root/'modules.json').write_text(json.dumps({"version":0,"roots":[{"type":"file","name":str(inc/'module.modulemap'),"external-contents":str(root/'empty.map')}]}))
PY
    args+=(-vfsoverlay "$out/modules.json")
fi
if [[ "${PROFILE:-}" = release ]]; then args+=(-O -file-prefix-map "$PWD=/build/SayHand" -debug-prefix-map "$PWD=/build/SayHand"); fi
"$swift" "${args[@]}" -parse-as-library -static -emit-library -module-name SayHandNative -import-objc-header macos/Bridge.h macos/*.swift -o "$out/libSayHandNative.a"
echo "cargo:rustc-link-search=native=$toolchain/lib/swift/macosx"
echo "cargo:rustc-link-search=native=$sdk/usr/lib/swift"
echo "cargo:rustc-link-search=native=$out"
echo 'cargo:rustc-link-lib=static=SayHandNative'
