#!/bin/bash
# Local packages default to ad hoc. No implicit uploads or notarization.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/env.sh
source scripts/release-env.sh
[[ "$(uname -m)" == arm64 ]] || { echo "Apple Silicon required" >&2; exit 1; }
identity="${SAYHAND_SIGN_ID:--}"
mkdir -p .build dist
work="$(mktemp -d "$PWD/.build/pkg.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
inputs="$(python3 -B scripts/build-fingerprint.py)"
if [[ "${SAYHAND_SKIP_BUILD:-}" != 1 ]]; then
    cargo build --release --bin sayhand --locked -j "${CARGO_BUILD_JOBS:-1}"
    [[ "$(python3 -B scripts/build-fingerprint.py)" = "$inputs" ]] || { echo 'Build inputs changed' >&2; exit 1; }
    shasum -a 256 target/release/sayhand >.build/raw-mac.sha256
    echo "$inputs" >.build/raw-inputs.sha256
else
    [[ "$(cat .build/raw-inputs.sha256)" = "$inputs" ]] && shasum -a 256 -c .build/raw-mac.sha256 || {
        echo "No matching verified build. Rebuild without SAYHAND_SKIP_BUILD." >&2
        exit 1
    }
fi
stage="$work/image"
app="$stage/SayHand.app"
resources="$app/Contents/Resources"
mac="$app/Contents/MacOS"
mkdir -p "$mac" "$resources" "$work/SayHand.iconset"
cp target/release/sayhand "$mac/"
/usr/bin/strip -S -x "$mac/sayhand"
cp macos/Info.plist "$app/Contents/"
/usr/bin/plutil -lint "$app/Contents/Info.plist"
cp assets/ball.png LICENSE "$resources/"
SAYHAND_TARGET=aarch64-apple-darwin python3 tools/third_party.py "$resources/ThirdPartyLicenses.txt"
# Offline by default. Explicitly prepare verified model inputs before a full build.
speech="${SAYHAND_LOCAL_SPEECH:-auto}"
if [[ "$speech" == 1 || ( "$speech" == auto && -f .build/speech-assets/sherpa.h ) ]]; then
    python3 -B scripts/local_speech.py --build "$app"
    subopts=(--force --sign "$identity" --options runtime)
    if [[ "$identity" != "-" ]]; then subopts+=(--timestamp); fi
    codesign "${subopts[@]}" "$mac/sayhand-speech"
    codesign --verify --strict "$mac/sayhand-speech"
    lipo "$mac/sayhand-speech" -verify_arch arm64
    python3 -B scripts/local_speech.py --probe "$app"
elif [[ "$speech" != 0 && "$speech" != auto ]]; then
    echo "Invalid SAYHAND_LOCAL_SPEECH value" >&2
    exit 1
fi
# Use the complete upstream icon (ball and pointer) at its largest resolution.
sips -s format png assets/icon.ico --out "$work/Icon.png" >/dev/null
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [[ $scale == 2 ]]; then suffix="@2x"; fi
        sips -z "$((size*scale))" "$((size*scale))" "$work/Icon.png" --out "$work/SayHand.iconset/icon_${size}x${size}${suffix}.png" >/dev/null
    done
done
iconutil -c icns "$work/SayHand.iconset" -o "$resources/SayHand.icns"
for lang in en zh-Hans; do
    mkdir -p "$resources/$lang.lproj"
    cp "macos/$lang.lproj/InfoPlist.strings" "$resources/$lang.lproj"
done
# Derive the two shipped copies from the exact plist placed in this bundle.
python3 - "$app/Contents/Info.plist" "$resources/ReadMe.txt" <<'PY'
import plistlib, re, sys
from pathlib import Path
info = plistlib.loads(Path(sys.argv[1]).read_bytes())
version, build, system = (info[key] for key in (
    'CFBundleShortVersionString', 'CFBundleVersion', 'LSMinimumSystemVersion'))
if not all(re.fullmatch(r'[0-9]+(?:\.[0-9]+)*', value) for value in (version, build, system)):
    raise SystemExit('Invalid bundle version')
heading, body = Path('macos/ReadMe.txt').read_text(encoding='utf-8').split('\n', 1)
if heading != 'SayHand for Mac':
    raise SystemExit('Unexpected ReadMe heading. Use the bundle metadata for versions.')
Path(sys.argv[2]).write_text(f'{heading} {version} ({build})  ·  Apple Silicon  ·  macOS {system}+\n{body}', encoding='utf-8')
PY
cp "$resources/ReadMe.txt" "$stage/"
ln -s /Applications "$stage/Applications"
ln -s SayHand.app/Contents/MacOS/sayhand "$stage/sayhand"
opts=(--force --sign "$identity" --options runtime --entitlements macos/SayHand.entitlements)
if [[ "$identity" != "-" ]]; then opts+=(--timestamp); fi
codesign "${opts[@]}" "$app"
codesign --verify --deep --strict --verbose=2 "$app"
lipo "$mac/sayhand" -verify_arch arm64
if LC_ALL=C grep -F -a -q "$HOME/" "$mac/sayhand"; then
    echo "Build directory is embedded in binary" >&2; exit 1
fi
otool -L "$mac/sayhand" >"$work/links.txt"
if tail -n +2 "$work/links.txt" | grep -E '/Users/|/opt/|/usr/local/'; then
    echo "Found a non-system runtime dependency" >&2
    exit 1
fi
"$mac/sayhand" mac-self-test
name="SayHand-Mac-arm64"
if [[ "$identity" == "-" ]]; then name="$name-local";fi
if [[ "${SAYHAND_APP_ONLY:-}" != 1 ]]; then
    hdiutil create -quiet -fs HFS+ -srcfolder "$stage" -volname SayHand -format UDZO "$work/$name.dmg"
    if [[ "$identity" != "-" ]]; then codesign --timestamp --sign "$identity" "$work/$name.dmg"; fi
    hdiutil verify "$work/$name.dmg" >"$work/verify.txt"
    mv -f "$work/$name.dmg" dist/
fi
[[ "$(python3 -B scripts/build-fingerprint.py)" = "$inputs" ]] || { echo 'Packaging inputs changed' >&2; exit 1; }
if [[ -e dist/SayHand.app ]]; then
    [[ -f dist/SayHand.app/Contents/Resources/ThirdPartyLicenses.txt && ! -L dist/SayHand.app ]] || { echo "Unexpected existing bundle in dist" >&2;exit 1; }
    mv dist/SayHand.app "$work/previous.app"
fi
mv "$app" dist/
ln -sfn SayHand.app/Contents/MacOS/sayhand dist/sayhand
(
    cd dist
    if [[ "${SAYHAND_APP_ONLY:-}" == 1 ]]; then
        shasum -a 256 SayHand.app/Contents/MacOS/sayhand >SHA256SUMS
    else
        shasum -a 256 "$name.dmg" SayHand.app/Contents/MacOS/sayhand >SHA256SUMS
    fi
    echo "$inputs" > build-inputs.sha256
    shasum -a 256 build-inputs.sha256 >> SHA256SUMS
    shasum -a 256 -c SHA256SUMS
)
