#!/usr/bin/env python3
"""Replay speech from macOS local voices. The app only reads PCM files.

The check compares the first and last loud syllables to the intervals actually
kept by the hands-free gate. It cannot assess what a remote ASR would hear.
"""
import argparse
from array import array
import hashlib
import json
import math
import os
from pathlib import Path
import random
import subprocess
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[1]
RATE = 24000
BLOCK = 960
ADDITIONAL = {
    "Samantha": ["Move this file to the archive.", "Please select the item on the right.",
                 "Type the words summer vacation.", "Show me where to click.", "No, pick Friday."],
    "Meijia": ["把资料拖进归档文件夹。", "将所有文字替换为周五下午见。", "在网页里搜索浅水湾。", "别点，帮我画个箭头。", "开始，停一下。"],
    "Tingting": ["停。", "停止。", "不对，先停下来。", "打开文本编辑。", "把这行改成周六。"],
}


def synthesize(folder, name, speaker, speed, line):
    path = folder/(name+".wav")
    if not path.is_file():
        subprocess.run(["/usr/bin/say", "-v", speaker, "-r", str(speed), "-o", path,
                        "--file-format=WAVE", "--data-format=LEI16@24000", line], check=True, timeout=45)
    with wave.open(str(path)) as reader:
        assert (reader.getnchannels(),reader.getsampwidth(),reader.getframerate()) == (1,2,RATE)
        data = array("h",reader.readframes(reader.getnframes()))
    return data


def stimuli(lab, source):
    tasks = json.loads((lab/"catalog.json").read_text())["cases"]
    assert len(tasks) == 10
    for number, task in enumerate(tasks,1):
        name = f"case-{number:02d}"
        pcm = synthesize(source, name, "Tingting", 235, task["query"])
        for lead in (0, 1, 5, 25, 50):
            yield f"{name}-pre{lead:02d}", True, array("h",[0])*(lead*BLOCK)+pcm
    for voice, lines in ADDITIONAL.items():
        for rate in [185,255]:
            for idx,line in enumerate(lines):
                name = f"{voice}-{rate}-{idx}"
                pcm = synthesize(source, name, voice, rate, line)
                for lead in (0,25):
                    yield f"{name}-pre{lead:02d}", True, array("h",[0])*(lead*BLOCK)+pcm
    rng = random.Random(123)
    for hz in (50,60,80,119,160,200,300):
        yield f"hum-{hz}", False, array("h",(int(math.sin(i*hz*math.tau/RATE)*5200) for i in range(3*RATE)))
    yield "fan", False, array("h",(rng.randint(-2800,2800) for _ in range(3*RATE)))
    yield "keys", False, array("h",(rng.randint(-4000,4000) if i%5800<400 else 42 for i in range(3*RATE)))
    yield "silence", False, array("h",[0])*(3*RATE)


def check(exe, folder, env, samples):
    path = folder/"input.wav"
    with wave.open(str(path),"wb") as w:
        w.setparams((1,2,RATE,0,"NONE","not compressed"))
        w.writeframes(samples.tobytes())
    p = subprocess.run([exe,"mic","--wav",path], cwd=folder, env=env, stdin=subprocess.DEVNULL,
                       capture_output=True, text=True, check=True, timeout=30)
    result = json.loads(next(line[4:] for line in p.stdout.splitlines() if line.startswith("VAD ")))
    assert result["rate"] == RATE
    return result["ranges"]


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary",type=Path,default=ROOT/"dist/sayhand")
    ap.add_argument("--lab",type=Path,default=ROOT/".build/mac-lab")
    ap.add_argument("--out",type=Path,required=True)
    a = ap.parse_args()
    os.umask(0o077)
    exe = a.binary.resolve(strict=True)
    root = a.out.resolve()
    root.mkdir(parents=True,exist_ok=False)
    source = root/"synthetic"
    source.mkdir()
    results = []
    with tempfile.TemporaryDirectory(dir=root) as home:
        folder = Path(home)
        env = dict(HOME=home, SAYHAND_HOME=home, TMPDIR=home, LANG="en_US.UTF-8",
                   PATH="/usr/bin:/bin:/usr/sbin:/sbin", SAYHAND_AUDIO_FILES_ONLY="1")
        help_text = subprocess.check_output([exe,"--help"],env=env,cwd=folder,text=True,timeout=20)
        if "mic [--wav 文件]" not in help_text:
            raise SystemExit("Requires offline WAV support. No audio test started.")
        for name, speech, samples in stimuli(a.lab.resolve(),source):
            ranges = check(exe, folder, env, samples)
            ends = None
            if speech:
                first = next(i for i,x in enumerate(samples) if abs(x)>1900)
                last = len(samples)-1-next(i for i,x in enumerate(reversed(samples)) if abs(x)>1900)
                ends = [first,last]
                ok = all(any(start<=point<stop for start,stop in ranges) for point in ends)
            else:
                ok = not ranges
            results.append(dict(name=name, speech=speech, ok=ok, ranges=ranges, endpoints=ends,
                                pcm_sha256=hashlib.sha256(samples.tobytes()).hexdigest()))
            if not ok or len(results)%10==0:
                print("PASS" if ok else "FAIL", len(results),name,ends,ranges,flush=True)
    failed = [r["name"] for r in results if not r["ok"]]
    assert len(results)==120
    summary = dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(), passed=len(results)-len(failed),
                   speech=110, negative=10, failed=failed, cases=results)
    (root/"summary.json").write_text(json.dumps(summary,indent=2))
    print("VAD", summary["passed"],"/",len(results))
    if failed: raise SystemExit(1)


if __name__=="__main__":
    main()
