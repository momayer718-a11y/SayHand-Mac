#!/usr/bin/env python3
"""Replay synthetic speech through the actual bundled recognizers and agent.

Use a loopback-only delayed transcription peer and a scripted visual reply.
No test speech, private configuration, screen or credential leaves this Mac.
This measures dispatch latency, not the response time of a real vision API.
"""
import argparse
import base64
import hashlib
import http.server
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import threading
import time

from websockets.exceptions import ConnectionClosed
from websockets.sync.server import serve
from fixture_suite import Fixture, plan
from hold_timing import hold_report
from offline_run import ROOT, TOKEN
from practice_suite import settings


CASES = {
    "launch": ("打开计算器", "direct"),
    "search": ("点击右上角的搜索按钮", "vision"),
    "input": ("在搜索框里输入北京天气", "vision"),
    "disagree": ("在空白便笺里输入“周三上午十点开会”。", "provider"),
    "correction": ("打开日历，算了，改成计算器", "provider"),
    "conflict": ("打开日历", "provider"),
    "disabled": ("打开计算器", "provider"),
}


def run(exe, root, case, baseline=False):
    phrase, route = CASES[case]
    if baseline:
        route = "provider"
    audio_key = "test-speech-only"
    counts = {"frames": 0, "committed": 0}
    errors = []

    def voice(c):
        try:
            assert c.request.headers["Authorization"] == "Bearer " + audio_key
            assert json.loads(c.recv(timeout=20))["type"] == "session.update"
            for raw in c:
                msg = json.loads(raw)
                if msg["type"] == "input_audio_buffer.append":
                    assert base64.b64decode(msg["audio"], validate=True)
                    counts["frames"] += 1
                    # Except for the explicit conflict, no provider-supplied
                    # characters arrive during the hold. They cannot pass for
                    # local recognition or make the local streams agree.
                    if case == "conflict" and counts["frames"] == 6:
                        c.send(json.dumps(dict(type="conversation.item.input_audio_transcription.delta",
                                               delta="不要打开", item_id="one")))
                elif msg["type"] == "input_audio_buffer.commit":
                    counts["committed"] += 1
                    c.send(json.dumps(dict(type="input_audio_buffer.committed", item_id="one")))
                    time.sleep(.85)
                    c.send(json.dumps(dict(type="conversation.item.input_audio_transcription.completed",
                                           transcript="点击搜索" if case == "conflict" else phrase, item_id="one")))
        except ConnectionClosed:
            pass
        except Exception as exc:
            errors.append(type(exc).__name__)

    with serve(voice, "127.0.0.1", 0, compression=None, close_timeout=1) as socket, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as vision, \
            tempfile.TemporaryDirectory(dir=root) as tmp:
        vision.case, vision.steps, vision.images = "sim", plan("sim"), []
        vision.heard, vision.recordings, vision.finish = False, [], threading.Event()
        threading.Thread(target=socket.serve_forever, daemon=True).start()
        threading.Thread(target=lambda: vision.serve_forever(.05), daemon=True).start()
        home = Path(tmp).resolve()
        wav = root / (case + ".wav")
        if not wav.exists():
            subprocess.run(["/usr/bin/say", "-o", wav, "-v", "Tingting", "-r", "200",
                            "--file-format=WAVE", "--data-format=LEI16@24000", phrase], check=True, timeout=40)
        config = home / "settings.toml"
        url = f"http://127.0.0.1:{socket.socket.getsockname()[1]}/v1"
        cfg = settings("openai", vision.server_port, "").replace("hedge_ms=15000", "hedge_ms=0")
        cfg = cfg.replace('streaming_model=""', f'''streaming_model="gpt-live-transcribe"
languages=["zh","en"]
url="{url}"
key_env="SAYHAND_TEST_AUDIO"''')
        if not baseline and case == "disabled":
            cfg = cfg.replace("[session]", "[session]\nfast_hold=false")
        config.write_text(cfg)
        env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", HOME=str(home), TMPDIR=str(home), LANG="en_US.UTF-8",
                   SAYHAND_HOME=str(home), SAYHAND_FAKE_TOKEN=TOKEN, SAYHAND_AUDIO_FILES_ONLY="1",
                   SAYHAND_TEST_AUDIO=audio_key, SAYHAND_SIM_LOCAL_SPEECH="0" if baseline else "1")
        cmd = [exe, "run", "--config", config, "--sim", ROOT/"testdata/sim/sim.json",
               "--wav", wav, "--once", "18"]
        out = root / (case + (".before.log" if baseline else ".log"))
        with out.open("wb") as stdout:
            proc = subprocess.Popen(cmd, env=env, cwd=home, stdin=subprocess.DEVNULL, stdout=stdout, stderr=stdout)
            try:
                proc.wait(timeout=38)
            except subprocess.TimeoutExpired:
                proc.send_signal(signal.SIGINT)
                proc.wait(timeout=8)
                raise
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
                vision.shutdown()
                socket.shutdown()
        events = [json.loads(line) for p in sorted((home / "logs-test").glob("run-*.jsonl"))
                  for line in p.read_text().splitlines() if line.strip()]
        report = hold_report(events)
        ready = {e["name"] for e in events if e["ev"] == "hold_decoder" and e["ready"]}
        report.update(decoders=sorted(ready), images=len(vision.images), case=case, route=route, baseline=baseline,
                      simulated=True, cloud_api=False, audio_sha256=hashlib.sha256(wav.read_bytes()).hexdigest())
        print(json.dumps(report, ensure_ascii=False), flush=True)
        assert proc.returncode == 0 and not errors and not vision.recordings and counts["frames"] > 0
        assert events[0]["execute"] is False and events[-1]["ev"] == "exit"
        assert not any(e.get("execute") or e["ev"] == "mic_open" for e in events)
        assert all(k not in str(events) and k not in out.read_text() for k in (TOKEN, audio_key))
        assert report["one_release_one_submission"] and counts["committed"] == 1
        assert ready == (set() if baseline or case == "disabled" else {"zh", "both"})
        if not baseline and case not in ("disabled", "conflict"):
            assert report["preview_while_held"] and report["preview_source"] in ("zh", "both")
        assert report["local_final"] == (route != "provider")
        if not baseline and case == "disagree":
            assert report["local_agreement"] is False
        if route != "provider":
            assert report["local_agreement"] is True
        assert report["direct_app"] == (route == "direct")
        assert (report["release_to_submit_ms"] >= 800) == (route == "provider")
        assert ("语音：" + ("点击搜索" if case == "conflict" else phrase)) in out.read_text()
        if route == "direct":
            assert not vision.images and report["release_to_first_call_ms"] is not None
            assert "com.apple.calculator" in out.read_text()
        else:
            assert vision.images and report["release_to_first_change_ms"] is not None
        return report


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary", type=Path, default=ROOT / "dist/sayhand")
    ap.add_argument("--baseline", type=Path, help="Replay each identical WAV without local decoding on this binary.")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--cases", choices=tuple(CASES), nargs="+", default=list(CASES))
    args = ap.parse_args()
    if not __debug__:
        raise RuntimeError("Assertions required")
    os.umask(0o077)
    target = args.out.resolve()
    target.mkdir(parents=True, exist_ok=False)
    exe = args.binary.resolve(strict=True)
    result = {"sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
              "cases": [run(exe, target, case) for case in args.cases]}
    if args.baseline:
        old = args.baseline.resolve(strict=True)
        result["baseline_sha256"] = hashlib.sha256(old.read_bytes()).hexdigest()
        result["baseline"] = [run(old, target, case, True) for case in args.cases]
        for before, after in zip(result["baseline"], result["cases"], strict=True):
            assert before["audio_sha256"] == after["audio_sha256"]
    (target / "report.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
