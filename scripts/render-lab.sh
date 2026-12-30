#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/env.sh
out="${1:-$PWD/.build/mac-lab}"
mkdir -p "$out" .build
swift="$(xcrun -f swiftc)"
sdk="$(xcrun --show-sdk-path)"
inc="$(cd "$(dirname "$swift")/.." && pwd)/include/swift"
args=(-target arm64-apple-macosx14.0 -sdk "$sdk" -module-cache-path "$PWD/.build/swift-modules" -swift-version 5)
if grep -qs 'module SwiftBridging' "$inc/module.modulemap" && grep -qs 'module SwiftBridging' "$inc/bridging.modulemap"; then
    : > .build/lab.empty
    python3 - "$inc" <<'PY'
import sys,json
from pathlib import Path
root=Path('.build').resolve()
entry={"type":"file","name":sys.argv[1]+'/module.modulemap',"external-contents":str(root/'lab.empty')}
(root/'lab.overlay').write_text(json.dumps({"version":0,"roots":[entry]}))
PY
    args+=(-vfsoverlay "$PWD/.build/lab.overlay")
fi
"$swift" "${args[@]}" -parse-as-library scripts/render-lab.swift -o .build/render-lab
.build/render-lab "$PWD/testdata/mac/index.html" "$out" "$PWD/scripts/check-lab.js" "${2:-0}" "${@:3}"
