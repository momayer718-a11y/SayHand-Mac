#!/usr/bin/env python3
"""Hash the inputs shared by the Mac app and its Rust test executable.

The digest identifies this source set. Compiler versions, signing and the
final stripped app's own hash must still be recorded separately.
"""
import hashlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FILES = ("Cargo.lock", "Cargo.toml", "build.rs", "LICENSE", ".cargo/config.toml",
         "testdata/sim/prices_down.png", "scripts/build-fingerprint.py", "scripts/mac_defaults.py",
         "scripts/native.sh", "scripts/env.sh", "scripts/release-env.sh",
         "scripts/package.sh", "scripts/local_speech.py", "tools/speech-assets.json", "tools/third_party.py")
DIRS = ("src", "macos", "defaults", "assets", "tools/licenses/macos")


def fingerprint(root=ROOT):
    files = [root/name for name in FILES]
    for name in DIRS:
        files.extend(p for p in (root/name).rglob("*")
                     if p.is_file() and p.name != ".DS_Store" and "__pycache__" not in p.parts)
    result = hashlib.sha256()
    for p in sorted(files):
        if p.is_symlink():
            raise RuntimeError(f"Expected regular build input: {p.relative_to(root)}")
        result.update(str(p.relative_to(root)).encode("utf-8") + bytes(1))
        result.update(hashlib.sha256(p.read_bytes()).digest())
    return result.hexdigest()


if __name__ == "__main__":
    print(fingerprint())
