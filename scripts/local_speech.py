#!/usr/bin/env python3
"""Prepare verified optional macOS speech resources. The application never downloads code."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / ".build" / "speech-assets"
MANIFEST = ROOT / "tools" / "speech-assets.json"
FILES = json.loads(MANIFEST.read_text())
MODELS = {
    "zh": "sherpa-onnx-streaming-zipformer-zh-int8-2025-06-30",
    "both": "sherpa-onnx-x-asr-160ms-streaming-zipformer-transducer-zh-en-int8-2026-06-05",
}
LIB = "sherpa-onnx-v2.0.4-osx-arm64-static-no-tts-lib"
PARTS = {"encoder.int8.onnx", "decoder.onnx", "joiner.int8.onnx", "tokens.txt"}


def verify(path, expected):
    if path.is_symlink() or not path.is_file() or path.stat().st_size != expected["size"]:
        raise ValueError(f"Missing or wrong size for {path.name}. Run scripts/local_speech.py --download")
    with path.open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != expected["sha256"]:
            raise ValueError(f"Checksum mismatch for {path.name}")


def prepare(download=False):
    if CACHE.is_symlink():
        raise ValueError("Expected a private build directory")
    CACHE.mkdir(parents=True, exist_ok=True)
    for name, item in FILES.items():
        if Path(name).name != name or not item["url"].startswith(
            ("https://github.com/", "https://raw.githubusercontent.com/")
        ):
            raise ValueError("Unexpected speech manifest entry")
        path = CACHE / name
        if not path.exists() and download:
            with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
                fresh = Path(tmp) / name
                subprocess.run(["/usr/bin/curl", "-q", "-fsSL", "--proto", "=https", "--retry", "2",
                                "--max-time", "600", "--max-filesize", str(item["size"]),
                                "-o", fresh, item["url"]], check=True)
                verify(fresh, item)
                fresh.rename(path)
        verify(path, item)
    print(f"Verified {len(FILES)} speech inputs")


def extract(stem, dest, sdk=False):
    dest.mkdir(parents=True, exist_ok=False)
    seen = set()
    with tarfile.open(CACHE / (stem + ".tar.bz2"), "r|bz2") as archive:
        for m in archive:
            name = Path(m.name).name
            if sdk:
                if (m.name != f"{stem}/lib/{name}" or not name.endswith(".a")
                        or "portaudio" in name or "cxx-api" in name):
                    continue
            elif m.name != f"{stem}/{name}" or name not in PARTS:
                continue
            if not m.isfile() or name in seen or not 0 < m.size < 200_000_000:
                raise ValueError("Invalid member in verified speech archive")
            with archive.extractfile(m) as src, (dest / name).open("xb") as out:
                shutil.copyfileobj(src, out)
            seen.add(name)
    if (sdk and not {"libonnxruntime.a", "libsherpa-onnx-c-api.a"} <= seen) or (not sdk and seen != PARTS):
        raise ValueError(f"Incomplete components for {stem}")


def build(app):
    root = app / "Contents"
    resource = root / "Resources"
    exe = root / "MacOS" / "sayhand-speech"
    with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
        lib = Path(tmp) / "lib"
        extract(LIB, lib, sdk=True)
        subprocess.run(["/usr/bin/clang++", "-std=c++17", "-mmacosx-version-min=14.0",
                        "-O3", "-Wall", "-Wextra", "-I", CACHE, ROOT / "macos/SpeechWorker.cpp",
                        *sorted(lib.glob("*.a")), "-framework", "Accelerate", "-framework", "Foundation",
                        "-framework", "CoreML", "-framework", "CoreFoundation", "-o", exe], check=True)
        subprocess.run(["/usr/bin/strip", "-S", "-x", exe], check=True)
    for model, stem in MODELS.items():
        extract(stem, resource / "Speech" / model)
    with (resource / "ThirdPartyLicenses.txt").open("ab") as out:
        title = ("\n\nLocal speech components\n" + LIB + "\n" + "\n".join(MODELS.values())
                 + "\nASR models and sherpa-onnx under Apache-2.0. Model sources and licenses\n"
                 + "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-zh-int8-2025-06-30\n"
                 + "https://github.com/Gilgamesh-J/X-ASR\n"
                 + "https://github.com/k2-fsa/sherpa-onnx\n")
        out.write(title.encode())
        for name, item in FILES.items():
            out.write(f"\n{name}  {item['url']}\nSHA-256 {item['sha256']}\n".encode())
            if name.endswith(".txt"):
                out.write((CACHE / name).read_bytes() + b"\n")


def probe(app):
    root = app.resolve() / "Contents"
    exe = root / "MacOS" / "sayhand-speech"
    if exe.is_symlink() or not exe.is_file():
        raise ValueError("Missing speech worker")
    for model in MODELS:
        base = root / "Resources" / "Speech" / model
        if {p.name for p in base.iterdir() if not p.is_symlink() and p.is_file()} != PARTS:
            raise ValueError(f"Bad resources for {model}")
        # Exercise the signed binary and a fresh stream. No microphone or service.
        result = subprocess.run([exe, model], cwd=base, env={}, input=bytes.fromhex("feffffff ffffffff"),
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True, timeout=30)
        if result.stdout != b"\x03\x00\x00\x00SH1" + bytes(8):
            raise ValueError("Unrecognized speech worker response")
    print("Local speech workers loaded both models and reset their streams")


if __name__ == "__main__":
    os.umask(0o077)
    ap = argparse.ArgumentParser(description=__doc__)
    group = ap.add_mutually_exclusive_group()
    group.add_argument("--download", action="store_true")
    group.add_argument("--build", type=Path, metavar="STAGED_APP")
    group.add_argument("--probe", type=Path, metavar="APP")
    args = ap.parse_args()
    if args.probe:
        probe(args.probe)
    else:
        prepare(args.download)
        if args.build:
            build(args.build)
