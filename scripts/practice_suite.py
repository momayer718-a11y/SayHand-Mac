#!/usr/bin/env python3
"""Run 10 Mac practice scenarios through three isolated paths of the actual CLI.

Screens are local WebKit snapshots. Actions and transcription are scripted by
a loopback peer, and the real engine must produce the required simulator state
transitions in order, without posting system input. This is not an assessment
of recognition quality, model choice or physical desktop task success.
"""
import argparse
from array import array
import base64
from copy import deepcopy
import hashlib
import http.server
import json
import math
import os
from pathlib import Path
import re
import signal
import struct
import subprocess
import tempfile
import threading
import time
import wave

from fixture_suite import Fixture
from hold_timing import hold_report
from offline_run import ROOT, TOKEN, stream

MODES = ("text", "hold", "vad")
WIDTH, HEIGHT = 1280, 800


def at(box):
    l, t, r, b = box
    assert 0 <= l < r <= WIDTH and 0 <= t < b <= HEIGHT, box
    return (l+r)//2, (t+b)//2


def build(case, frames, lab, folder):
    states = {}
    stages = sorted((f for f in frames if f["index"] == case-1), key=lambda f: f["stage"])
    steps, expected = [], []
    for f in stages:
        name, a = f["name"], f["action"]
        assert re.fullmatch(r'case\d+_\d+', name)
        image = (lab/(name+".png")).resolve()
        assert image.parent == lab and image.is_file()
        state = dict(image=str(image), on=[])
        states[name] = state
        if not a:
            continue
        kind = a["kind"]
        action = dict(do=kind)
        rule = dict(do=kind, to=f"case{case}_{f['stage']+1}", delay_ms=90)
        if a.get("box"):
            rule["box"] = a["box"]
            x, y = at(a["box"])
            action.update(x=x, y=y)
        if kind.endswith("click"):
            action.update(target="练习区目标", small=False)
        elif kind == "drag":
            rule["drop"] = a["dropBox"]
            tx, ty = at(a["dropBox"])
            action.update(to_x=tx, to_y=ty)
        elif kind == "scroll":
            action.update(direction="down", notches=8)
        elif kind in ("type_text", "hotkey"):
            rule["text"] = "^"+re.escape(a["value"].lower())+"$"
            action["text" if kind == "type_text" else "keys"] = a["value"]
        elif kind == "draw":
            x = a["box"][0]
            steps.append(("draw", dict(id="target", shape="arrow", text=None, fill="none",
                            color="red", stay="keep", points=[[x-186,y-66],[x-6,y]])))
            continue
        else:
            raise ValueError(kind)
        state["on"].append(rule)
        expected.append(rule["to"])
        steps.append(("act", dict(steps=[action])))
    spec = folder/"practice.json"
    spec.write_text(json.dumps(dict(start=f"case{case}_0", states=states), ensure_ascii=False))
    return spec, steps, expected


def size_of(data_url):
    encoded = base64.b64decode(data_url.split(",", 1)[1])
    offset = encoded.index(bytes.fromhex("ff c0"))
    h, w = struct.unpack_from(">HH", encoded, offset+5)
    return w, h


def scale(args, w, h):
    answer = deepcopy(args)
    for item in answer.get("steps", []):
        for attr, ratio in (("x",w/WIDTH), ("y",h/HEIGHT), ("to_x",w/WIDTH), ("to_y",h/HEIGHT)):
            if attr in item:
                item[attr] = round(item[attr]*ratio)
    if "points" in answer:
        answer["points"] = [[round(x*w/WIDTH),round(y*h/HEIGHT)] for x,y in answer["points"]]
    return answer


class LabPeer(Fixture):
    def do_POST(self):
        s = self.server
        assert self.headers.get("Authorization") == "Bearer "+TOKEN
        length = int(self.headers.get("Content-Length", 0))
        assert 0 < length < 40_000_000
        raw = self.rfile.read(length)
        if self.path in ("/v1/audio/transcriptions", "/v1/tools/asr"):
            assert b"RIFF" in raw and b"WAVE" in raw and b"audio/wav" in raw
            with s.lock:
                s.recordings += 1
            # Key-down and hands-free audio can both produce provisional slices.
            # Return the complete transcript only for audio containing the last
            # voiced part, including any re-send of a finalized cumulative slice.
            if s.first_voice in raw:
                s.saw_start = True
            complete = s.last_voice in raw
            if complete:
                s.saw_end = True
            response = dict(text=s.query if complete else "", duration_ms=round(s.seconds*1000))
            return self.send_body(json.dumps(response).encode())
        assert self.path == ("/responses" if s.mode=="vad" else "/v1/responses"), self.path
        payload = json.loads(raw)
        if s.mode == "vad" and not payload.get("stream"):
            assert isinstance(payload["input"],str) and not payload.get("tools")
            value = "是" if payload.get("top_logprobs") else "能"
            body = dict(output=[dict(type="message",content=[dict(type="output_text",text=value)])],
                        usage=dict(input_tokens=2, output_tokens=1))
            return self.send_body(json.dumps(body).encode())
        assert payload.get("stream") and payload.get("tools")
        frames = [c["image_url"] for p in payload["input"] if isinstance(p.get("content"), list)
                  for c in p["content"] if c.get("type") == "input_image"]
        if s.query in json.dumps(payload["input"], ensure_ascii=False):
            s.heard = True
        with s.lock:
            s.requests += 1
            n = s.requests
            s.images += len(frames)
        if n <= len(s.steps):
            name, args = s.steps[n-1]
            # DeepSeek may also send crops. Derive coordinates using the full frame.
            w, h = max((size_of(u) for u in frames), key=lambda d: d[0]*d[1])
            args = scale(args, w, h)
        else:
            name, args = "done", {}
        self.send_body(stream(n, name, args), content="text/event-stream")
        if name == "done":
            s.finish.set()


def red_pixels(file):
    dest = file.with_suffix(".bmp")
    subprocess.run(["/usr/bin/sips", "-s", "format", "bmp", file, "--out", dest],
                   check=True, stdout=subprocess.DEVNULL, timeout=15)
    b = dest.read_bytes()
    dest.unlink()
    offset = struct.unpack_from("<I", b, 10)[0]
    w,h = struct.unpack_from("<ii", b, 18)
    stride = struct.unpack_from("<H", b, 28)[0]//8
    assert w == WIDTH and abs(h) == HEIGHT and stride in (3, 4)
    n = 0
    for y in range(405, 505):
        row = offset + ((h-1-y) if h>0 else y)*w*stride
        for x in range(930, 1135):
            start = row+x*stride
            blue,green,red = b[start:start+3]
            n += int(red>160 and red>green+55 and red>blue+45)
    return n


def settings(provider, port, live):
    return f"""[app]
proxy="none"
[model]
provider="{provider}"
session=false
quick=false
hedge_ms=15000
[provider.{provider}]
api="{provider}"
url="http://127.0.0.1:{port}{'' if provider=='deepseek' else '/v1'}"
key_env="SAYHAND_FAKE_TOKEN"
live="{live}"
small_height=0
twice=false
second_look=false
ahead=false
plain_after_ms=0
[transcribe.{provider}]
streaming_model=""
[session]
away_s=0
[budget]
total_usd=10.0
[log]
text=false
dir="logs-test"
"""


def exercise(exe, root, lab, catalog, case, mode):
    name = f"{mode}-{case:02d}"
    entry = catalog["cases"][case-1]
    query = entry["query"]
    provider = "deepseek" if mode=="vad" else "openai"
    wav = root/f"case-{case:02d}.wav"
    if mode != "text" and not wav.exists():
        subprocess.run(["/usr/bin/say", "-v", "Tingting", "-r", "235", "-o", wav,
                        "--file-format=WAVE", "--data-format=LEI16@24000", query], check=True, timeout=30)
    with tempfile.TemporaryDirectory(dir=root) as tmp, http.server.ThreadingHTTPServer(("127.0.0.1",0), LabPeer) as peer:
        home = Path(tmp)
        spec, steps, expected = build(case, catalog["frames"], lab, home)
        peer.lock = threading.Lock()
        peer.finish = threading.Event()
        peer.steps, peer.query, peer.mode = steps, query, mode
        peer.images = peer.requests = peer.recordings = 0
        peer.heard = peer.saw_start = peer.saw_end = False
        cfg = home/"settings.toml"
        cfg.write_text(settings(provider, peer.server_port, "deepseek" if mode=="vad" else ""))
        args = [exe, "run", "--config", cfg, "--sim", spec, "--once", "48"]
        if mode == "text":
            args.extend(["--say", query])
        else:
            args.extend(["--wav", wav])
            with wave.open(str(wav)) as reader:
                assert (reader.getnchannels(), reader.getsampwidth(), reader.getframerate()) == (1, 2, 24000)
                peer.seconds = reader.getnframes()/reader.getframerate()
                # The PCM16 reader normalizes via floats and emits 32767-scale samples.
                source = array("h", reader.readframes(reader.getnframes()))
                begin = next(i for i,x in enumerate(source) if abs(x) > 1900)
                end = max(i for i,x in enumerate(source) if abs(x) > 1900)
                peer.first_voice = array("h", (x-1 if x>0 else x+1 if x<0 else 0
                    for x in source[begin:begin+32])).tobytes()
                peer.last_voice = array("h", (x-1 if x>0 else x+1 if x<0 else 0
                    for x in source[max(0,end-31):end+1])).tobytes()
        shots = root/(name+"-shots")
        if case == 9:
            shots.mkdir()
            args.extend(["--shots", shots])
        env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", LANG="en_US.UTF-8",
                   HOME=tmp, TMPDIR=tmp, SAYHAND_HOME=tmp, SAYHAND_FAKE_TOKEN=TOKEN,
                   SAYHAND_AUDIO_FILES_ONLY="1")
        threading.Thread(target=lambda: peer.serve_forever(.05), daemon=True).start()
        path = root/(name+".log")
        with path.open("wb") as out:
            start = time.monotonic()
            proc = subprocess.Popen(args, env=env, cwd=home, stdout=out, stderr=out, stdin=subprocess.DEVNULL)
            try:
                while proc.poll() is None and not peer.finish.wait(.05) and time.monotonic()-start<58:
                    pass
                if proc.poll() is None:
                    time.sleep(1.45 if case == 9 else .65)
                    proc.send_signal(signal.SIGINT)
                proc.wait(timeout=10)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
                peer.shutdown()
        events = [json.loads(line) for f in sorted((home/"logs-test").glob("run-*.jsonl"))
                  for line in f.read_text().splitlines() if line.strip()]
        stdout = path.read_text(errors="replace")
        assert TOKEN not in stdout and TOKEN not in str(events)
        steps_seen = [e for e in events if e["ev"] == "step"]
        moves = [e.get("to") for e in events if e["ev"] == "sim"]
        calls = [e.get("action","") for e in events if e["ev"] == "call"]
        timing = {}
        for event in events:
            timing.setdefault(event["ev"], event.get("t",0))
        def interval(origin, dest):
            if origin in timing and dest in timing:
                return timing[dest] - timing[origin]
        decision = "heard" if mode == "vad" else "said"
        result = dict(case=case, title=entry["name"], mode=mode, exit=proc.returncode, simulated=True,
                      paid_requests=0, images=peer.images, requests=peer.requests, audio_parts=peer.recordings,
                      matches=peer.heard, expected=expected, transitions=moves,
                      first_voice=peer.saw_start, last_voice=peer.saw_end,
                      ms=dict(launch_to_exit=round((time.monotonic()-start)*1000),
                              recognized_to_request=interval(decision,"ask"),
                              request_to_action=interval("ask","call"),
                              recognized_to_action=interval(decision,"call"),
                              recognized_to_transition=interval(decision,"sim"),
                              recognized_to_first_step_complete=interval(decision,"step")))
        if mode == "hold":
            result["hold"] = hold_report(events)
        if case == 9:
            result["arrow_pixels"] = max((red_pixels(p) for p in shots.glob("*.png")),default=0)
        (root/(name+".json")).write_text(json.dumps(dict(result, events=events), ensure_ascii=False,indent=2))
        assert proc.returncode == 0 and peer.finish.is_set(), (name, stdout[-240:])
        assert peer.heard and peer.images >= 1, result
        if mode == "hold":
            assert result["hold"]["one_release_one_submission"], result
        assert (peer.recordings > 0 and peer.saw_start and peer.saw_end) if mode != "text" else peer.recordings == 0, result
        assert all(e.get("execute") is not True for e in events) and "✓ 完成" in stdout
        assert len(calls)==len(steps)+1 and calls[-1] == "done", (calls, result)
        assert moves == expected, result
        if case == 9:
            assert not steps_seen and result["arrow_pixels"] >= 130, result
        else:
            assert len(steps_seen) == len(steps) and all("Done" in e["result"] for e in steps_seen), result
        return result


def summarize(results):
    grouped = {}
    for mode in MODES:
        rows = [r["ms"] for r in results if r["mode"]==mode]
        if not rows: continue
        stats = {}
        for metric in rows[0]:
            vals = sorted(r[metric] for r in rows if r[metric] is not None)
            if vals:
                stats[metric] = dict(n=len(vals),p50=vals[math.ceil(len(vals)*.50)-1],
                                      p95=vals[math.ceil(len(vals)*.95)-1])
        grouped[mode] = stats
    return grouped


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",type=Path,default=ROOT/"dist/sayhand")
    parser.add_argument("--lab",type=Path,default=ROOT/".build/mac-lab")
    parser.add_argument("--out",type=Path,default=ROOT/".build"/("practice-"+str(int(time.time()))))
    parser.add_argument("--modes",nargs="+",choices=MODES,default=MODES)
    parser.add_argument("--cases",nargs="+",type=int,choices=list(range(1,11)),default=range(1,11))
    a = parser.parse_args()
    os.umask(0o077)
    lab = a.lab.resolve()
    exe = a.binary.resolve(strict=True)
    catalog = json.loads((lab/"catalog.json").read_text())
    assert len(catalog["cases"]) == 10 and len(catalog["frames"]) == 27
    root = a.out.resolve()
    root.mkdir(parents=True, exist_ok=False)
    passed, failed = [], []
    for mode in a.modes:
        for case in a.cases:
            try:
                data = exercise(exe, root, lab, catalog, case, mode)
                print("PASS", mode, case, data["title"], data["ms"]["launch_to_exit"], flush=True)
                passed.append(data)
            except Exception as e:
                print("FAIL", mode, case, repr(e), flush=True)
                failed.append([mode, case])
    summary = dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),passed=passed,
                   failed=failed,simulated_latency_ms=summarize(passed),paid_requests=0)
    (root/"summary.json").write_text(json.dumps(summary,ensure_ascii=False,indent=2))
    print("RESULT",len(passed),"passed",len(failed),"failed")
    if failed: raise SystemExit(1)


if __name__=="__main__":
    main()
