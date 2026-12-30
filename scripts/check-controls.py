#!/usr/bin/env python3
"""Offscreen AppKit feedback and consent tests. Only accepts a private test build.

The Rust executor is unchanged. The diagnostic Swift library renders its own
NSViews, supplies a fictional foreground and routes native event objects to
AppKit controls in memory. A fixed loopback server reads pictures and answers
with one predefined action. The control state must reflect the accepted input.
"""
import argparse
import base64
from contextlib import contextmanager
import hashlib
import http.server
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import time

from fixture_suite import Fixture
from offline_run import ROOT, TOKEN, stream
from practice_suite import settings, size_of
from private_encoder import check_imports, isolated_sources
from recognition_board import scan

FIRST = "周一上午十点开会 Mac e\u0301 🖐🏽"
FINAL = "改成周三下午见"
QUERY = "按编号在本地练习区执行指定动作"
NOTICE = "在练习窗口点击保存按钮。"
STEPS = [
    ("select-editor", dict(do="click", x=160, y=147), {"clicks": 1}),
    ("unicode", dict(do="type_text", text=FIRST), {"text": FIRST}),
    ("select-all", dict(do="hotkey", keys="cmd+a"), {"text": FIRST}),
    ("revise", dict(do="type_text", text=FINAL), {"text": FINAL}),
    ("save", dict(do="click", x=165, y=296), {"saved": [FINAL]}),
    ("pin", dict(do="click", x=322, y=297), {"pinned": True}),
    ("secondary", dict(do="right_click", x=150, y=411), {"right": 1}),
    ("double", dict(do="double_click", x=150, y=411), {"double": 1}),
    ("drag", dict(do="drag", x=157, y=417, to_x=436, to_y=479), {"drops": 1}),
    ("down", dict(do="scroll", x=750, y=361, direction="down", notches=5), {"wheel": 5}),
    ("up", dict(do="scroll", x=750, y=361, direction="up", notches=5), {"wheel": 10}),
    ("unpin", dict(do="click", x=322, y=297), {"pinned": False, "saved": [FINAL]}),
]

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def verify(build):
    proof = json.loads((build/"private-build.json").read_text())
    exe = build/"target/release/sayhand"
    if exe.is_symlink() or exe.resolve() != exe or not proof.get("test_only") or proof["physical_input"] is not False:
        raise ValueError("Only an isolated AppKit build is allowed")
    if sha(exe) != proof["program"] or proof["program"] == sha(ROOT/"dist/sayhand"):
        raise ValueError("Diagnostic identity mismatch")
    header, source = isolated_sources()
    if (hashlib.sha256((header + source).encode()).hexdigest() != proof["private_bridge"]
            or (build/"macos/Bridge.h").read_text() != header
            or (build/"macos/Controls.swift").read_text() != source):
        raise ValueError("Private bridge changed, recompile this diagnostic")
    current = subprocess.check_output([sys.executable, "-B", ROOT/"scripts/build-fingerprint.py"], text=True).strip()
    if proof["inputs"] != current or current != (ROOT/"dist/build-inputs.sha256").read_text().strip():
        raise ValueError("Diagnostic sources do not match this Mac build")
    check_imports(exe)
    with tempfile.TemporaryDirectory() as d:
        r = subprocess.check_output([exe, "mac-self-test"], cwd=d, text=True, timeout=15,
                                    env=environment(d))
        # Swift and Rust use independent stdout buffers when piped.
        if sorted(r.splitlines()) != ["ISOLATED_CONTROLS_V1",
                "Swift bridge · display geometry · keyboard mapping · renderer OK"]:
            raise ValueError("Missing private AppKit endpoint")
    return exe, proof

def environment(home):
    return dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", LANG="en_US.UTF-8",
                HOME=str(home), TMPDIR=str(home), SAYHAND_HOME=str(home),
                SAYHAND_FAKE_TOKEN=TOKEN, SAYHAND_AUDIO_FILES_ONLY="1")

class Peer(Fixture):
    def do_POST(self):
        s = self.server
        try:
            assert self.path == "/v1/responses"
            assert self.headers["Authorization"] == "Bearer " + TOKEN
            n = int(self.headers["Content-Length"])
            assert 0 < n < 40000000
            data = json.loads(self.rfile.read(n))
            assert data["stream"] and data["tools"]
            with s.lock:
                s.calls += 1
                s.total += 1
                assert s.calls <= 2
                images = [c["image_url"] for p in data["input"] if isinstance(p.get("content"),list)
                          for c in p["content"] if c.get("type") == "input_image"]
                name, args = "done", {}
                if s.calls == 1:
                    assert s.query in json.dumps(data["input"], ensure_ascii=False)
                    assert images
                    full = [i for i in images if abs(size_of(i)[0] / size_of(i)[1] - 1.5) < .03]
                    image = full[-1]
                    w, h = size_of(image)
                    assert w >= 500 and h >= 320
                    frame = base64.b64decode(image.split(",", 1)[1], validate=True)
                    (s.path/(s.label + ".jpg")).write_bytes(frame)
                    s.pictures.append(hashlib.sha256(frame).hexdigest())
                    move = dict(s.action)
                    for k, factor in (("x", w/960), ("to_x", w/960), ("y", h/640), ("to_y", h/640)):
                        if k in move: move[k] = round(factor * move[k])
                    if s.label == "save" or (s.require_consent and s.label != "again"):
                        seen = scan(s.helper, image)
                        (s.path/"ocr.json").write_text(json.dumps(seen, ensure_ascii=False))
                        expected = "用户已经同意" if s.require_consent else "周三"
                        words = "".join("".join(x["text"].split()) for x in seen["labels"])
                        assert expected in words, seen["labels"]
                        if s.require_consent: assert expected not in s.query
                    if move["do"].endswith("click"): move.update(target="测试控件", small=False)
                    name, args = "act", {"steps":[move]}
                    s.started.set()
                self.send_body(stream(s.total, name, args), content="text/event-stream")
                if name == "done": s.done.set()
        except Exception as exc:
            s.errors.append(repr(exc)[:250])
            self.send_body(b"{}", 400)

def read_state(s):
    path = s.home/"controls.json"
    return json.loads(path.read_text()) if path.exists() else {}

def wait_for(s, predicate, message, timeout=12):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        assert not s.errors, s.errors
        assert s.proc.poll() is None, "Fixture exited at " + message
        if predicate(): return
        time.sleep(.03)
    raise AssertionError((message, read_state(s), s.errors))

@contextmanager
def process(exe, path, vision, confirm, *, manual_resume=False):
    path.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory() as d, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Peer) as s:
        home = Path(d)
        cfg = home/"settings.toml"
        text = settings("openai", s.server_port, "").replace("[session]", "[session]\nconfirm_each=" + str(confirm).lower())
        if manual_resume:
            text = text.replace("[session]", "[session]\ngo_on_s=0.0")
        cfg.write_text(text)
        assert 'proxy="none"' in text and 'url="http://127.0.0.1:' in text and 'key_env="SAYHAND_FAKE_TOKEN"' in text
        s.path, s.home, s.helper = path, home, vision
        s.require_consent = confirm
        s.errors, s.pictures, s.lock, s.total = [], [], threading.Lock(), 0
        s.started, s.done = threading.Event(), threading.Event()
        thread = threading.Thread(target=s.serve_forever, args=(.05,), daemon=True)
        thread.start()
        # The private bridge is mandatory. Its simulated screen, focus and
        # in-process event destination are linked in place of all desktop APIs.
        with (path/"driver.log").open("wb") as out:
            s.proc = subprocess.Popen([exe, "run", "--config", cfg, "--start", "--execute"],
                cwd=home, env=dict(environment(home), SAYHAND_TEST_NOTICE="1" if confirm else "0"),
                stdin=subprocess.PIPE, stdout=out, stderr=out)
            try:
                wait_for(s, lambda: read_state(s).get("active"), "offscreen capture")
                time.sleep(.5)
                yield s
                assert not s.errors and not read_state(s)["visible"]
            finally:
                if s.proc.poll() is None:
                    s.proc.send_signal(signal.SIGINT)
                    try: s.proc.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        s.proc.kill()
                        s.proc.wait()
                s.proc.stdin.close()
                s.shutdown()
                thread.join(timeout=2)
                history = [json.loads(line) for p in (home/"logs-test").glob("run-*.jsonl")
                           for line in p.read_text().splitlines() if line.strip()]
                assert TOKEN not in str(history) and TOKEN.encode() not in (path/"driver.log").read_bytes()
                (path/"events.json").write_text(json.dumps(history, ensure_ascii=False, indent=2))
                s.events = history
                (path/"state.json").write_text(json.dumps(read_state(s), ensure_ascii=False))
        assert s.proc.returncode == 0 and history[0]["ev"] == "start" and history[0]["execute"]
        assert history[-1]["ev"] == "exit" and not any(e["ev"] == "sim" for e in history)
        assert not read_state(s)["active"]

def request(s, label, action, text):
    with s.lock:
        s.calls, s.label, s.action, s.query = 0, label, action, text
        s.started.clear()
        s.done.clear()
    s.proc.stdin.write((text + "\n").encode())
    s.proc.stdin.flush()
    wait_for(s, s.started.is_set, label + " request")

def check_input(exe, out, helper):
    rows = []
    with process(exe, out/"input", helper, False) as s:
        for n, (label, action, wanted) in enumerate(STEPS, 1):
            request(s, label, action, f"{QUERY} {n}")
            wait_for(s, s.done.is_set, label + " completion")
            time.sleep(.45)
            state = read_state(s)
            assert not state["held"] and not state["buttons"] and not state["visible"], state
            assert not state["modifiers"], state
            if label == "select-all": assert state["flagsChanged"] == 2, state
            assert all(state[k] == v for k, v in wanted.items()), (label, wanted, state)
            if label == "drag": assert abs(state["dragX"]-436) < 2 and abs(state["dragY"]-479) < 2
            if label == "down": assert state["scroll"] > 0
            if label == "up": assert state["scroll"] == 0
            rows.append(dict(label=label, state=state))
            print("PASS", label, flush=True)
        assert s.total == len(rows) * 2 and len(set(s.pictures)) >= 7
    steps = [e for e in s.events if e["ev"] == "step"]
    assert len(steps) == len(rows) and all(e["result"].startswith("Done") for e in steps)
    (out/"actions.json").write_text(json.dumps(rows, ensure_ascii=False, indent=2))
    return dict(actions=len(rows), unique_frames=len(set(s.pictures)), frames=len(s.pictures),
                events=rows[-1]["state"]["events"], step_results=len(steps), stuck=0)

def send(s, name):
    i = read_state(s)["signal"] + 1
    file = s.home/"next"
    file.write_text(name)
    file.rename(s.home/f"signal-{i}")
    wait_for(s, lambda: read_state(s)["signal"] == i, name)

def check_consent(exe, out, helper, scenario):
    with process(exe, out/scenario, helper, True) as s:
        request(s, scenario, dict(do="click", x=166, y=295), NOTICE)
        time.sleep(.85)
        state = read_state(s)
        assert not state["clicks"] and not state["saved"] and s.calls == 1
        if scenario in ("focus", "replace", "interrupt", "stop"):
            send(s, scenario)
            time.sleep(.65)
        if scenario == "expired":
            time.sleep(60.5)
        send(s, "confirm")
        if scenario in ("allow", "single"):
            wait_for(s, s.done.is_set, "accepted")
            time.sleep(.6)
            assert read_state(s)["saved"] == [""]
            if scenario == "single":
                request(s, "again", dict(do="click", x=166, y=295), NOTICE+" 再试一次。")
                time.sleep(.7)
                assert s.calls == 1 and read_state(s)["saved"] == [""]
                send(s, "stop")
        else:
            time.sleep(.8)
            assert not read_state(s)["clicks"] and not read_state(s)["saved"]
        assert not read_state(s)["buttons"] and not read_state(s)["held"]
    decisions = [e for e in s.events if e["ev"] == "local_consent"]
    approvals = sum(e["accepted"] for e in decisions)
    assert approvals == int(scenario in ("single", "allow"))
    assert all(e["exact"] for e in decisions)
    if scenario in ("focus","replace","expired"):
        assert decisions and not any(e["valid"] for e in decisions)
    print("PASS consent", scenario, flush=True)
    return dict(scenario=scenario, accepted=approvals, clicks=read_final(s.path)["clicks"],
                recorded=len(decisions))

def read_final(path):
    return json.loads((path/"state.json").read_text())

CAUSES = ("interrupt", "stop", "focus", "invalidated", "unavailable")
SENTENCE = "周三在公园见面请记得带上水杯和雨伞"

def check_interruption(exe, out, helper, work, cause, run):
    # The Swift fixture takes a snapshot and delivers the signal on its main
    # thread as the nth event is being handled. There is no polling gap between
    # the cutoff and the beginning of the post-interruption event record.
    case = f"mid-{work}-{cause}-{run}"
    with process(exe, out/case, helper, False, manual_resume=True) as s:
        if work == "type":
            request(s, "edit", STEPS[0][1], "把编辑焦点移到便笺。")
            wait_for(s, s.done.is_set, "editor ready")
            time.sleep(.45)
            assert read_state(s)["clicks"] == 1
            action = dict(do="type_text", text=SENTENCE)
            query = "在便笺中写下" + SENTENCE
        else:
            action = dict(do="drag", x=157, y=417, to_x=522, to_y=540)
            query = "把卡片拖到空白区域。"
        send(s, f"arm {work} {cause}")
        request(s, "partial", action, query)
        wait_for(s, lambda: read_state(s)["boundary"], case + " reached")
        # Wait past the initial 3 s default resume delay, including during
        # manual takeover where reaching this deadline must not auto-resume.
        time.sleep(3.35)
        assert not s.errors
        state = read_state(s)
        assert not state["visible"] and not state["held"] and not state["buttons"]
        assert not state["modifiers"] and not state["saved"]
        if cause == "invalidated":
            assert not state["active"]
    last = read_final(s.path)
    before = last["boundary"]
    assert before["work"] == work and before["cause"] == cause
    assert last["focus"] == before["focus"] + int(cause == "focus")
    assert not last["active"] and not last["held"] and not last["buttons"] and not last["modifiers"]
    assert last["events"] == before["events"] + len(last["afterBoundary"])
    assert all(last[k] == before[k] for k in ("text", "keys", "dragX", "dragY"))
    if work == "type":
        assert before["keys"] == 5 and before["text"] == SENTENCE[:5]
        assert not before["held"] and not before["buttons"] and not last["afterBoundary"]
    else:
        assert before["buttons"] == 16 and 195.5 <= before["dragX"] < 515
        # kCGEventLeftMouseUp is the one required release for a held drag.
        assert last["afterBoundary"] == [2]
    print("PASS", case, "only releases", last["afterBoundary"], flush=True)
    return dict(case=case, work=work, cause=cause, run=run, before=before["events"],
                releases=len(last["afterBoundary"]), added_input=0, stuck=0)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--only", choices=("input","single","focus","replace","interrupt","stop","expired","midstep"))
    parser.add_argument("--cause", choices=CAUSES, help="single cause for --only midstep")
    parser.add_argument("--work", choices=("type", "drag"), help="single operation for --only midstep")
    args = parser.parse_args()
    if not __debug__: parser.error("Assertions required")
    if (args.cause or args.work) and args.only != "midstep":
        parser.error("--cause and --work require --only midstep")
    os.umask(0o077)
    exe, build = verify(args.build.resolve())
    out = args.out.resolve()
    out.mkdir(parents=True, mode=0o700)
    helper = out/"vision"
    subprocess.run(["xcrun", "clang", "-O1", "-Wall", "-Wextra", "-fobjc-arc", "-mmacosx-version-min=14.0",
                    "-framework", "AppKit", "-framework", "Vision", ROOT/"scripts/vision-text.m", "-o", helper], check=True)
    summary = dict(build=build, real_desktop=False, synthetic_input=True, paid_requests=0, consent=[])
    if args.only in (None, "input"):
        summary["feedback"] = check_input(exe, out, helper)
    for scenario in ("single", "focus", "replace", "interrupt", "stop", "expired"):
        if args.only in (None, scenario):
            summary["consent"].append(check_consent(exe, out, helper, scenario))
    if args.only in (None, "midstep"):
        summary["midstep"] = []
        for n in range(1, 2 if args.only else 4):
            for cause in ((args.cause,) if args.cause else CAUSES):
                for work in ((args.work,) if args.work else ("type", "drag")):
                    summary["midstep"].append(check_interruption(exe, out, helper, work, cause, n))
    summary["complete"] = args.only is None
    (out/"report.json").write_text(json.dumps(summary, indent=2))

if __name__ == "__main__":
    main()
