#!/bin/bash
# Verify the local bundle and the copy inside the image, with no GUI launch.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .build
mount="$(mktemp -d "$PWD/.build/dmg-read.XXXXXXXX")"
attached=0
finish() {
    if [[ "$attached" = 1 ]]; then hdiutil detach -quiet "$mount" || { echo 'Image is busy' >&2;return 1; }; fi
    rmdir "$mount"
}
trap finish EXIT
(cd dist && shasum -a 256 -c SHA256SUMS)
image="$(awk '$2 ~ /\.dmg$/ {print $2}' dist/SHA256SUMS)"
case "$image" in
    SayHand-Mac-arm64-local.dmg|SayHand-Mac-arm64.dmg) ;;
    *) echo 'Missing or unexpected image in SHA256SUMS' >&2;exit 1 ;;
esac
hdiutil verify -quiet "dist/$image"
hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mount" "dist/$image"
attached=1
for app in dist/SayHand.app "$mount/SayHand.app"; do
    codesign --verify --deep --strict --verbose=2 "$app"
    codesign -dvv "$app" 2>&1 | grep -E 'Identifier=|Signature=|flags=|Runtime Version'
    exe="$app/Contents/MacOS/sayhand"
    speech="$app/Contents/MacOS/sayhand-speech"
    if [[ -f "$speech" ]]; then
        codesign --verify --strict "$speech"
        lipo "$speech" -verify_arch arm64
        python3 -B scripts/local_speech.py --probe "$app"
    elif [[ "${SAYHAND_LOCAL_SPEECH:-auto}" == 1 ]]; then
        echo "Missing local speech worker" >&2
        exit 1
    fi
    lipo "$exe" -verify_arch arm64
    xcrun vtool -show-build "$exe" | grep -E 'minos 14\.0'
    python3 - "$app" <<'PY'
from pathlib import Path
import os,plistlib,subprocess,sys
app=Path(sys.argv[1])
root=app/"Contents"
info=plistlib.loads((root/"Info.plist").read_bytes())
assert info['CFBundleIdentifier']=='app.sayhand.mac'
assert info['LSMinimumSystemVersion']=='14.0'
assert info['LSUIElement'] is True and info['NSMicrophoneUsageDescription']
header, content=(root/'Resources/ReadMe.txt').read_text(encoding='utf-8').split('\n',1)
assert header == ('SayHand for Mac %s (%s)  ·  Apple Silicon  ·  macOS %s+' % (
    info['CFBundleShortVersionString'], info['CFBundleVersion'], info['LSMinimumSystemVersion']))
assert Path('macos/ReadMe.txt').read_text(encoding='utf-8') == 'SayHand for Mac\n'+content
assert info == plistlib.loads(Path('macos/Info.plist').read_bytes())
signature=subprocess.run(['codesign','-d','-vv',app],capture_output=True,check=True)
assert b'runtime' in signature.stderr
cmd=subprocess.run(['codesign','-d','--entitlements','-','--xml',app],capture_output=True,check=True)
entitlements=plistlib.loads(cmd.stdout)
assert entitlements.get('com.apple.security.device.audio-input') is True
assert not entitlements.get('com.apple.security.get-task-allow')
for extra in ['LICENSE','ThirdPartyLicenses.txt','SayHand.icns','ball.png','zh-Hans.lproj/InfoPlist.strings','en.lproj/InfoPlist.strings']:
    assert (root/'Resources'/extra).stat().st_size>0,extra
for file in root.rglob('*'):
    if file.is_file():
        assert not file.is_symlink()
        assert file.name not in ('.env','settings.toml','chatgpt.dat') and file.suffix not in ('.dat','.key','.pem','.jsonl','.log')
        blob=file.read_bytes()
        for needle in (b'sayhand-mock-offline-test-token', b'sample private value', b'OPENAI_API_KEY=sk-', os.fsencode(str(Path.home())+'/')):
            assert needle not in blob,('private or test material', file.name)
print('Bundle metadata, entitlements, resources and private-path scan OK')
PY
done
cmp "$mount/sayhand" dist/sayhand
cmp "$mount/ReadMe.txt" "$mount/SayHand.app/Contents/Resources/ReadMe.txt"
cmp "$mount/ReadMe.txt" dist/SayHand.app/Contents/Resources/ReadMe.txt
cmp "$mount/SayHand.app/Contents/Resources/ThirdPartyLicenses.txt" dist/SayHand.app/Contents/Resources/ThirdPartyLicenses.txt
[[ "$(readlink "$mount/Applications")" == /Applications ]]
echo "DMG_OK $image"
