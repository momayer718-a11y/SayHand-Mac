#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
app="${1:-$PWD/dist/SayHand.app}"
mkdir -p .build
for item in zh-light en-dark; do
    # LaunchServices treats a bundle in ~/Applications as an independent app.
    # Keep fixture settings outside Documents/Desktop to avoid requesting access.
    dir="$(mktemp -d "${TMPDIR:-/tmp}/sayhand-ui-$item.XXXXXXXX")"
    echo "$dir"
    touch "$dir/.ui-fixture"
    printf '[app]\nlanguage = "%s"\nproxy = "none"\n' "${item%-*}" >"$dir/settings.toml"
    if [[ -d "$app" ]]; then
        open -n -W --env "SAYHAND_HOME=$dir" --env SAYHAND_AUDIO_FILES_ONLY=1 --env SAYHAND_UI_TEST=1 --env "SAYHAND_UI_STYLE=${item#*-}" --env OPENAI_API_KEY= --env DEEPSEEK_API_KEY= --stdout "$dir/stdout" --stderr "$dir/stderr" "$app" --args guide
    else
        SAYHAND_HOME="$dir" SAYHAND_AUDIO_FILES_ONLY=1 SAYHAND_UI_TEST=1 SAYHAND_UI_STYLE="${item#*-}" OPENAI_API_KEY= DEEPSEEK_API_KEY= "$app" guide >"$dir/stdout" 2>"$dir/stderr"
    fi
    cat "$dir/stdout"
    grep -q 'UI_TEST_OK' "$dir/stdout"
    for state in guide account key; do grep -q "^UI_PIXELS $state " "$dir/stdout"; done
    grep -q '^UI_LIVE_OK' "$dir/stdout"
    grep -q '^UI_HELD_OK' "$dir/stdout"
    for pic in guide account key controls task live-listen live-busy live-sent held-first held-busy held-release held-queue held-sent confirm permissions; do test -s "$dir/$pic.png"; done
done
