#!/usr/bin/env python3
"""Run repeatable checks against a single, signed Mac build.

Each invocation runs the selected local suite only. No account, network model,
global mouse or microphone input. Native tests use a temporary Keychain item,
private PID events and a ScreenCaptureKit filter limited to the calibration
window. UI tests open the real app with a blank fixture. The optional controls
suite uses a separately built non-desktop bridge and reports its own identity.
The three long suites may each run in their own terminal.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT/"dist/sayhand"
APP = ROOT/"dist/SayHand.app"
PYTHON = sys.executable

def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("suite",choices=("unit","offline","stream","native","ui","soak","switching","bundle","audio","recognition","listening","windows","rtc","controls"))
    ap.add_argument("--controls-build", type=Path, help="private build from build-isolated.py")
    ap.add_argument("--reference",type=Path,help="audio comparison only, unmodified upstream src/audio.rs")
    ap.add_argument("--out",type=Path,required=True,help="private directory, common to all suites in this run")
    ap.add_argument("--app",type=Path,default=APP,help="UI test only. May point at the installed copy")
    a = ap.parse_args()
    if (a.suite == "controls") != bool(a.controls_build):
        ap.error("--controls-build is required only for the controls suite")
    if a.reference:
        if a.suite!="audio":
            ap.error("--reference is only valid in the audio suite")
        a.reference=a.reference.resolve(strict=True)
    os.chdir(ROOT)
    os.umask(0o077)
    if sys.version_info < (3,11) or not __debug__:
        ap.error("Run these tests with Python 3.11+ and assertions enabled.")
    out = a.out.resolve()
    out.mkdir(parents=True,exist_ok=True)
    suite = out/a.suite
    suite.mkdir() # use a fresh location, never replace earlier logs
    env = dict(os.environ, SAYHAND_HOME=str(suite/"user"), SAYHAND_AUDIO_FILES_ONLY="1",
               PYTHONDONTWRITEBYTECODE="1", CARGO_BUILD_JOBS="1")
    (suite/"user").mkdir()
    for key in ("OPENAI_API_KEY","DEEPSEEK_API_KEY","PYTHONOPTIMIZE","SAYHAND_UI_TEST"):
        env.pop(key,None)
    def inputs():
        fingerprint = subprocess.check_output([PYTHON,"-B","scripts/build-fingerprint.py"],text=True,env=env).strip()
        if fingerprint != (ROOT/"dist/build-inputs.sha256").read_text().strip():
            raise RuntimeError("Mac build inputs changed")
        sha = digest(BINARY)
        sums = (ROOT/"dist/SHA256SUMS").read_text().splitlines()
        if not any(row.split() == [sha,"SayHand.app/Contents/MacOS/sayhand"] for row in sums):
            raise RuntimeError("CLI differs from packaged application")
        return dict(sha256=sha,inputs=fingerprint)
    identity = inputs()
    subprocess.run(["codesign","--verify","--deep","--strict",APP],check=True)
    def save():
        tmp = suite/"receipt.tmp"
        tmp.write_text(json.dumps(result,indent=2)+"\n")
        tmp.replace(suite/"receipt.json")
    result = dict(**identity,suite=a.suite,began=int(time.time()),checks={},passed=False)
    save()

    def run(name,*args):
        print("Checking",a.suite,name,flush=True)
        start = time.monotonic()
        with (suite/(name+".log")).open("wb") as f:
            p = subprocess.run(args,env=env,cwd=ROOT,stdout=f,stderr=subprocess.STDOUT)
        # A loopback HTTP handler can fail in a worker thread while the
        # enclosing Python command returns zero. Keep both outcomes.
        trace = b"Traceback (most recent call last):" in (suite/(name+".log")).read_bytes()
        result["checks"][name] = dict(exit=p.returncode,traceback=trace,seconds=round(time.monotonic()-start,2))
        save()
        if p.returncode or trace:
            print("Failed",name,"see",suite/(name+".log"),file=sys.stderr,flush=True)
        return p.returncode == 0 and not trace

    def test(name,script,*args):
        return run(name,PYTHON,"-B","scripts/"+script,*args)
    if a.suite == "offline":
        test("desktop","desktop-lab.py","--self-check")
        test("cocoa","check-cocoa.py")
        test("trials","check-trial.py")
        test("preview","model-trial.py","--case","10","--mode","hold","--preview-dir",suite/"sample")
        test("uncued","model-trial.py","--case","10","--mode","live","--no-hints","--sample-video",
             "--preview-dir",suite/"uncued")
        test("cli","verify-cli.py","--out",suite/"cli.json")
        test("routing","check-routing.py","--out",suite/"routing.json")
        lab = suite/"lab"
        if run("lab","scripts/render-lab.sh",lab):
            test("voice","check-voice.py","--lab",lab,"--out",suite/"voice")
            test("practice","practice_suite.py","--lab",lab,"--out",suite/"practice")
        test("fixture","fixture_suite.py","--binary",BINARY,"--out",suite/"fixture")
        test("restarts","offline_run.py","--binary",BINARY,"--out",suite/"restarts","--rounds","20")
    if a.suite == "audio":
        args=["--reference",a.reference] if a.reference else []
        test("resampler","bench-resampler.py",*args)
    if a.suite == "controls":
        test("timing","bench-input.py","--out",suite/"timing.json")
        test("controls","check-controls.py","--build",a.controls_build.resolve(),"--out",suite/"run")
    if a.suite == "recognition":
        if test("assets","recognition_assets.py"):
            test("recognition","check-recognition.py","--out",suite/"station")
    if a.suite == "rtc":
        peer=ROOT/".build/rtc-peer/bin/python3"
        if test("assets","recognition_assets.py"):
            run("rtc",peer,"-B","scripts/check-rtc.py","--out",suite/"run","--cases",*map(str,range(1,12)))
    if a.suite == "stream":
        test("websocket","check-stream.py","--out",suite/"websocket")
    if a.suite == "unit":
        run("unit","scripts/test-mac.sh",suite/"rust")
    if a.suite == "windows":
        run("windows","scripts/check-windows.sh",suite/"build-inputs.sha256")
    if a.suite == "native":
        for name in ("mac-self-test","mac-keychain-test","mac-input-test","mac-guard-test","permissions"):
            run(name,BINARY,name)
        run("zh",BINARY,"mac-practice","--verify")
        run("en",BINARY,"mac-practice","--verify","--en")
        run("grid",BINARY,"mac-calibrate")
    if a.suite == "ui":
        app = a.app.resolve(strict=True)
        if digest(app/"Contents/MacOS/sayhand") != identity["sha256"]:
            raise RuntimeError("UI binary differs from tested build")
        subprocess.run(["codesign","--verify","--deep","--strict",app],check=True)
        run("ui","scripts/check-ui.sh",app)
    if a.suite == "bundle":
        run("doctor","scripts/doctor.sh")
        run("bundle","scripts/verify-bundle.sh")
        test("installer","check-install.py")
    if a.suite in ("soak","switching","listening"):
        copy = suite/"SayHand.app"
        subprocess.run(["/usr/bin/ditto",APP,copy],check=True)
        subprocess.run(["codesign","--verify","--deep","--strict",copy],check=True)
        exe = copy/"Contents/MacOS/sayhand"
        if digest(exe) != identity["sha256"]:
            raise RuntimeError("Soak copy differs from candidate")
        if a.suite=="listening":
            test(a.suite,"listen-soak.py","--binary",exe,"--out",suite/"run",
                 "--cycles","20","--seconds","720","--interval","30","--delay-second-ms","900","--mix-windows")
        else:
            flags = ["--alternate-windows","--delay-second-ms","500","--require-refresh"] if a.suite=="switching" else []
            test(a.suite,"offline_run.py","--binary",exe,"--out",suite/"run","--seconds","14400","--interval","30",*flags)

    result.update(ended=int(time.time()),passed=bool(result["checks"]) and
                  all(r["exit"] == 0 and not r["traceback"] for r in result["checks"].values()) and inputs()==identity)
    save()
    print(a.suite,"OK" if result["passed"] else "INCOMPLETE",identity["sha256"],flush=True)
    if not result["passed"]:
        raise SystemExit(1)

if __name__=="__main__":
    main()
