#!/usr/bin/env python3
"""Build a QA-only copy with an offscreen AppKit event sink, never for release.

Do not edit or use a production executable in this directory. This script
builds from the same Rust source but its Swift bridge has no route to user
windows. Both the source and the imported native symbols are checked before use.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from private_encoder import isolated_sources, check_imports

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
os.umask(0o077)

def fingerprint():
    return subprocess.check_output([sys.executable, "-B", "scripts/build-fingerprint.py"], text=True).strip()

def stage(folder):
    folder.mkdir(mode=0o700, parents=True, exist_ok=False)
    for name in ("src", "defaults", "assets", ".cargo"):
        shutil.copytree(ROOT/name, folder/name)
    for name in ("Cargo.toml", "Cargo.lock", "build.rs", "scripts/mac_defaults.py", "scripts/native.sh",
                 "macos/Settings.css", "macos/Settings.js", "testdata/sim/prices_down.png"):
        dest = folder/name
        dest.parent.mkdir(exist_ok=True, parents=True)
        shutil.copy2(ROOT/name, dest)
    # Only the function signatures used in these tests, no event tap definitions.
    native = folder/"macos"
    header, source = isolated_sources()
    (native/"Bridge.h").write_text(header)
    (native/"Controls.swift").write_text(source)
    return hashlib.sha256((header + source).encode()).hexdigest()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="new private staging folder")
    parser.add_argument("--swift-only", action="store_true")
    args = parser.parse_args()
    folder = args.out.resolve()
    src = fingerprint()
    bridge = stage(folder)
    env = os.environ.copy()
    for key in ("OPENAI_API_KEY", "DEEPSEEK_API_KEY", "CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS"):
        env.pop(key, None)
    env.update(CARGO_TARGET_DIR=str(folder/"target"), CARGO_BUILD_JOBS="1", CARGO_NET_OFFLINE="true",
               SAYHAND_AUDIO_FILES_ONLY="1", CARGO_PROFILE_RELEASE_LTO="false",
               CARGO_PROFILE_RELEASE_OPT_LEVEL="1", CARGO_PROFILE_RELEASE_STRIP="none")
    # Swift-only check works without compiling any Rust dependencies.
    subprocess.run(["/bin/bash", "scripts/native.sh", str(folder/".build/probe")],
                   cwd=folder, env=env, check=True)
    check_imports(folder/".build/probe/libSayHandNative.a")
    if args.swift_only:
        return
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release", "--bin", "sayhand", "-j1"],
                   cwd=folder, env=env, check=True)
    exe = folder/"target/release/sayhand"
    check_imports(exe)
    if src != fingerprint():
        raise ValueError("Mac inputs changed during the build")
    proof = dict(inputs=src, private_bridge=bridge, program=hashlib.sha256(exe.read_bytes()).hexdigest(),
                 physical_input=False, test_only=True)
    (folder/"private-build.json").write_text(json.dumps(proof, indent=2))
    print("Private AppKit build ready", proof["program"])

if __name__ == "__main__":
    main()
