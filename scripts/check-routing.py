#!/usr/bin/env python3
"""Check account selection, failure and recovery using two local HTTP origins.

Both origins use disposable strings and only synthetic data. No account is
created. The real binary runs its WAV and simulator paths with execution off.
"""
import argparse
import hashlib
import http.server
import json
import os
from pathlib import Path
import secrets
import signal
import subprocess
import tempfile
import threading
import time

from fixture_suite import COMMAND, Fixture, plan
from offline_run import ROOT, stream
from practice_suite import settings

CASES = ("shared-name", "official-name", "missing-audio", "missing-vision",
         "first", "audio-401", "vision-401", "vision-429", "audio-307",
         "vision-307", "reconnected")

class Service(Fixture):
    def do_GET(self):
        s = self.server
        # Opening even a text-only session warms the selected vision model.
        with s.lock:
            path = "/v1/models" if s.audio else "/v1/models/gpt-6.1-terra"
            auth = None if s.audio else ["Bearer " + s.token]
            if (self.path != path or self.headers.get_all("Authorization") != auth or
                    int(self.headers.get("Content-Length", "0"))):
                s.errors.append("unexpected warmup")
                return self.send_body(b"{}", 400)
            s.warmups += 1
            self.send_body(b'{"data":[]}')

    def do_POST(self):
        s = self.server
        with s.lock:
            try:
                assert self.path == ("/v1/audio/transcriptions" if s.audio else "/v1/responses")
                assert self.headers.get_all("Authorization") == ["Bearer " + s.token]
                n = int(self.headers["Content-Length"])
                assert 0 < n <= 4000000
                raw = self.rfile.read(n)
                assert len(raw) == n and not any(k.encode() in raw for k in s.markers)
                if s.audio:
                    assert b"audio/wav" in raw and b"RIFF" in raw and b"WAVE" in raw
                    assert b"input_image" not in raw
                else:
                    payload = json.loads(raw)
                    assert payload["stream"] and payload.get("tools")
                    assert b"audio/wav" not in raw
                    if not s.calls:
                        assert COMMAND in json.dumps(payload["input"], ensure_ascii=False)
                        assert b"input_image" in raw and b"data:image/" in raw
                s.calls += 1
                if s.status == 307:
                    self.send_response(307)
                    self.send_header("Location", s.other + "/forbidden")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                elif s.status != 200:
                    code = "insufficient_quota" if s.status == 429 else "invalid_api_key"
                    error = dict(code=code, message="Test refusal " + s.token)
                    self.send_body(json.dumps(dict(error=error)).encode(), s.status)
                elif s.audio:
                    self.send_body(json.dumps(dict(text=COMMAND, duration_ms=1500)).encode())
                    return
                else:
                    name, args = plan("sim")[0] if s.calls == 1 else ("done", {})
                    self.send_body(stream(s.calls, name, args), content="text/event-stream")
                    if name != "done":
                        return
            except Exception as exc:
                s.errors.append(type(exc).__name__)
                self.send_body(b"{}", 400)
            finally:
                if s.errors or s.status != 200 or (not s.audio and s.calls >= 2):
                    s.complete.set()

def origin(server):
    return f"http://127.0.0.1:{server.server_port}/v1"

def trial(exe, root, audio, vision, label, markers):
    first = label == "first"
    ok = first or label == "reconnected"
    blocked = label in CASES[:4]
    complete = threading.Event()
    for i, s in enumerate((audio, vision)):
        s.complete, s.calls, s.errors, s.warmups = complete, 0, [], 0
        s.token = markers[i + (0 if first else 2)]
        part = ("audio-" if s.audio else "vision-")
        s.status = int(label.removeprefix(part)) if label.startswith(part) else 200
    cfg = root/"settings.toml"
    text = settings("openai", vision.server_port, "").replace("hedge_ms=15000", "hedge_ms=0")
    key = "SAYHAND_FAKE_TOKEN" if label == "shared-name" else "SAYHAND_FAKE_AUDIO"
    text = text.replace('streaming_model=""', f'streaming_model=""\nurl="{origin(audio)}"\nkey_env="{key}"')
    if label == "official-name":
        text = text.replace("SAYHAND_FAKE_TOKEN", "OPENAI_API_KEY")
    assert text.count("http://127.0.0.1:") == 2 and 'proxy="none"' in text
    cfg.write_text(text)
    env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", HOME=str(root), TMPDIR=str(root),
               SAYHAND_HOME=str(root), SAYHAND_AUDIO_FILES_ONLY="1", LANG="en_US.UTF-8")
    if label != "missing-audio":
        env["SAYHAND_FAKE_AUDIO"] = audio.token
    if label != "missing-vision":
        env["OPENAI_API_KEY" if label == "official-name" else "SAYHAND_FAKE_TOKEN"] = vision.token
    args = [exe, "run", "--config", cfg, "--sim", ROOT/"testdata/sim/sim.json",
            "--wav", root/"test.wav", "--once", "5" if label == "missing-audio" else "20"]
    before = {p: p.stat().st_size for p in (root/"logs-test").glob("run-*.jsonl")}
    start = time.monotonic()
    with tempfile.TemporaryFile() as output:
        proc = subprocess.Popen(args, env=env, cwd=root, stdout=output, stderr=output,
                                stdin=subprocess.DEVNULL)
        try:
            while not complete.wait(.04) and proc.poll() is None:
                assert time.monotonic()-start < 30, "local service timed out"
            if complete.is_set():
                time.sleep(1.2)
                if proc.poll() is None:
                    proc.send_signal(signal.SIGINT)
            proc.wait(timeout=10)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
        output.seek(0)
        console = output.read()
    for s in (audio, vision):
        with s.lock:
            assert not s.errors, (label, s.errors)
    for file in root.rglob("*"):
        if file.is_file() and file.suffix != ".wav":
            assert not any(k.encode() in file.read_bytes() for k in markers), ("credential in file", file.name)
    assert not any(k.encode() in console for k in markers), "credential on console"
    events = [json.loads(line) for f in (root/"logs-test").glob("run-*.jsonl")
              for line in f.read_bytes()[before.get(f, 0):].splitlines() if line.strip()]
    changes = [e["to"] for e in events if e["ev"] == "sim" and e.get("to")]
    row = dict(case=label, audio=audio.calls, vision=vision.calls, warmups=vision.warmups,
               audio_warmups=audio.warmups, exit=proc.returncode,
               transitions=changes, elapsed_ms=round(1000*(time.monotonic()-start)))
    print(row, flush=True)
    assert not any(e.get("execute") for e in events)
    assert vision.warmups == int(not blocked or label == "missing-audio")
    assert audio.warmups == int(not blocked)
    if blocked:
        assert not complete.is_set() and not audio.calls and not vision.calls
        if label == "missing-audio":
            assert proc.returncode == 0 and "仅支持文字输入".encode() in console
            assert events[-1]["ev"] == "exit"
        else:
            assert proc.returncode > 0
    else:
        assert complete.is_set() and audio.calls >= 1 and proc.returncode == 0
        assert any(e["ev"] == "start" and not e["execute"] for e in events)
        assert events[-1]["ev"] == "exit"
        if label.startswith("audio-"):
            assert vision.calls == 0
        elif ok:
            assert (audio.calls, vision.calls) == (1, 2)
        else:
            assert vision.calls >= 1
    assert changes == (["browser"] if ok else [])
    return row

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT/"dist/sayhand")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if not __debug__:
        parser.error("This check requires assertions.")
    os.umask(0o077)
    exe = args.binary.resolve(strict=True)
    markers = ["fixture-" + secrets.token_hex(24) for _ in range(4)]
    server = http.server.ThreadingHTTPServer
    with tempfile.TemporaryDirectory() as home, server(("127.0.0.1", 0), Service) as audio, \
            server(("127.0.0.1", 0), Service) as vision:
        root = Path(home).resolve()
        subprocess.run(["/usr/bin/say", "-v", "Tingting", "-r", "210", "-o", root/"test.wav",
                        "--file-format=WAVE", "--data-format=LEI16@24000", COMMAND + "。"],
                       check=True, timeout=20)
        for s, other in ((audio, vision), (vision, audio)):
            s.audio, s.other = s is audio, origin(other)
            s.markers, s.lock = markers, threading.Lock()
            threading.Thread(target=s.serve_forever, args=(.04,), daemon=True).start()
        try:
            rows = [trial(exe, root, audio, vision, label, markers) for label in CASES]
        finally:
            for s in (audio, vision):
                s.shutdown()
    result = dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(), loopback_origins=2,
                  token_misroutes=0, markers_in_output=0, external_calls=0, cases=rows)
    args.out.write_text(json.dumps(result, indent=2) + "\n")

if __name__ == "__main__":
    main()
