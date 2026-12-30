#!/bin/bash
# Create a snapshot of the Mac branch, without touching the user's index.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
mkdir -p .build dist
stage="$(mktemp -d "$PWD/.build/source.XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
export GIT_INDEX_FILE="$stage/git.index"
cmp dist/build-inputs.sha256 <(python3 -B scripts/build-fingerprint.py)
git read-tree HEAD
git add --update -- .
git add -- README-macOS.md docs/macOS-*.md macos scripts src/mac tools/licenses/macos tools/speech-assets.json testdata/mac
git diff --cached --check -- . ':!tools/licenses/macos'
tree="$(git write-tree)"
sha="$(git rev-parse HEAD)"
git archive --format=zip --prefix=SayHand-Mac/ "$tree" -o "$stage/SayHand-Mac-source.zip"
python3 -B - "$stage" "$sha" "$tree" <<'PY'
import hashlib,json,os,subprocess,sys,zipfile
from pathlib import Path,PurePosixPath
stage=Path(sys.argv[1])
dest=stage/"SayHand-Mac-source.zip"
with zipfile.ZipFile(dest) as z:
    assert z.testzip() is None
    files={n.split("/",1)[1] for n in z.namelist() if not n.endswith("/")}
    expected=set(subprocess.check_output(["git","ls-files","-z"]).decode().strip("\0").split("\0"))
    assert files == expected, sorted(files ^ expected)
    assert {"Cargo.toml","Cargo.lock","LICENSE","README-macOS.md","macos/Bridge.h",
            "scripts/package.sh","scripts/install.py","src/mac/mod.rs","testdata/mac/index.html",
            "macos/SpeechWorker.cpp","src/mac/speech.rs","tools/speech-assets.json","scripts/local_speech.py"} <= files
    for n in sorted(files):
        p=PurePosixPath(n)
        assert not p.is_absolute() and ".." not in p.parts and all(d not in
            (".git",".build","target","dist","__pycache__","Profiles","logs") for d in p.parts),n
        assert p.name not in (".env","app.lock",".DS_Store","credentials.json","auth.json"),n
        assert p.suffix not in (".pem",".key",".p12",".log",".jsonl",".dat",".mobileprovision",".pyc",".dmg"),n
        assert p.name!="settings.toml" or n=="defaults/settings.toml",n
        info=z.getinfo("SayHand-Mac/"+n)
        assert not ((info.external_attr>>16)&0o170000)==0o120000,n
        b=z.read(info)
        assert os.fsencode(str(Path.home())+"/") not in b,n
        assert b"-----BEGIN PRIVATE KEY-----" not in b or n.startswith("scripts/"),n
        if n.endswith(".sh") and n.startswith("scripts/") and not n.endswith("env.sh"):
            assert (info.external_attr >> 16) & 0o100,n
    print("Verified",len(files),"source files")
record=dict(base_commit=sys.argv[2],source_tree=sys.argv[3],files=len(files),
            build_inputs_sha256=Path("dist/build-inputs.sha256").read_text().strip(),
            source_zip_sha256=hashlib.sha256(dest.read_bytes()).hexdigest())
(stage/"source.json").write_text(json.dumps(record,indent=2)+"\n")
PY
mv "$stage/SayHand-Mac-source.zip" dist/
mv "$stage/source.json" dist/
(
    cd dist
    grep -vE '  (source.json|SayHand-Mac-source.zip)$' SHA256SUMS >"$stage/hashes"
    shasum -a 256 SayHand-Mac-source.zip source.json >>"$stage/hashes"
    shasum -a 256 -c "$stage/hashes"
    mv "$stage/hashes" SHA256SUMS
)
