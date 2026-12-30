#!/bin/bash
# Local distribution check. It never submits archives or installs software.
# Exit 2 means a local-only build. Exit 1 means a candidate failed inspection.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
    "") ;;
    --stapled) ;;
    *) echo "usage: scripts/release-check.sh [--stapled]" >&2;exit 64;;
esac
app=dist/SayHand.app
dmg=dist/SayHand-Mac-arm64.dmg
(cd dist && shasum -a 256 -c SHA256SUMS)
codesign --verify --deep --strict "$app"
signature="$(codesign -d --verbose=4 "$app" 2>&1)"
if grep -q '^Signature=adhoc$' <<<"$signature"; then
    echo 'LOCAL_ONLY. Developer ID and notarization are still required for distribution.' >&2
    exit 2
fi
if ! grep -Eq '  SayHand-Mac-arm64\.dmg$' dist/SHA256SUMS; then
    echo "No signed disk image for this build" >&2; exit 1
fi
[[ -f "$dmg" && ! -L "$dmg" ]]
scripts/verify-bundle.sh
codesign --verify --strict "$dmg"
team=''
for path in "$app" "$dmg"; do
    details="$(codesign -d --verbose=4 "$path" 2>&1)"
    grep '^Authority=Developer ID Application: ' <<<"$details" >/dev/null
    grep '^Timestamp=' <<<"$details" >/dev/null
    id="$(sed -n 's/^TeamIdentifier=//p' <<<"$details")"
    [[ "$id" =~ ^[A-Z0-9]{10}$ ]] || { echo 'Missing signing team' >&2;exit 1; }
    if [[ -n "$team" && "$id" != "$team" ]]; then echo 'Mixed signing teams' >&2;exit 1; fi
    team="$id"
done
if [[ "${1:-}" == --stapled ]]; then
    xcrun stapler validate "$dmg"
    spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
    echo "Signed image passed ticket and local Gatekeeper checks. Test on a clean Mac separately."
else
    echo "Developer ID signatures match. Notarization and clean-machine installation are still unchecked."
fi
