#!/usr/bin/env python3
"""Compare the resampler to the pinned upstream version. No audio device or personal file access.

Uses only deterministic samples. Requires the original commit in the local Git
repository. Accept a matching, unmodified upstream src/audio.rs with --reference
when running from a source archive without a Git repository.
"""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]
REV="7a3c779adc402fa5731fdbd4f8d1de0f37a43a3b"
EXPECTED="14dd114d008ad87575bba8f5c5d23a71218aa28a1f013d94035963ef9c46da16"

def resampler(text):
    first=text.index("/// Streaming windowed-sinc")
    return text[first:text.index("/// Turns interleaved",first)]

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--reference",type=Path)
    a=p.parse_args()
    if platform.system()!="Darwin":
        p.error("The CPU clock used by the benchmark is Darwin-specific")
    raw=a.reference.read_bytes() if a.reference else subprocess.check_output(
        ["git","show",REV+":src/audio.rs"],cwd=ROOT)
    if hashlib.sha256(raw).hexdigest()!=EXPECTED:
        raise RuntimeError("Reference must be the unmodified upstream audio source")
    os.umask(0o077)
    (ROOT/".build").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT/".build",prefix="audio-check-") as d:
        d=Path(d)
        (d/"original.rs").write_text(resampler(raw.decode()))
        (d/"proposed.rs").write_text(resampler((ROOT/"src/audio.rs").read_text()))
        shutil.copyfile(ROOT/"scripts/bench-resampler.rs",d/"bench.rs")
        subprocess.run(["rustc","--edition","2024","-O","bench.rs","-o","bench"],cwd=d,check=True)
        subprocess.run([d/"bench"],cwd=d,check=True)

if __name__=="__main__": main()
