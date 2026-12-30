#!/usr/bin/env python3
"""Exercise SayHand's real WAV and screenshot paths with independent offline recognition.

Input is synthesized speech only. ASR has no phrase list. Apple Vision reads
the actual JPEG received by a local test peer. A restricted grammar connects
the two modalities. No prompts, action coordinates, labels or answer keys
are supplied to the recognizers. The simulated desktop is the only recipient.
"""
import argparse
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

from offline_run import ROOT, TOKEN
from practice_suite import settings
from recognition_assets import Recognizer, MODEL
from recognition_board import LocalPeer, prepare
from recognition_stream import audio_socket, TEST_AUDIO
from hold_timing import hold_report

MODES=("hold","vad","stream","live")
CANDIDATE=ROOT/"dist"/"sayhand"

def trial(dest,vision,decoder,case,mode):
    label=f"{mode}-{case:02d}"
    with tempfile.TemporaryDirectory(dir=dest) as d,http.server.ThreadingHTTPServer(("127.0.0.1",0),LocalPeer) as peer:
        home=Path(d)
        text,kind,expected,labels=prepare(home,vision,case,mode)
        peer.mode,peer.vision,peer.decoder=mode,vision,decoder
        peer.errors,peer.clips,peer.decisions=[],[],[]
        peer.actions=peer.disconnects=0
        peer.connections,peer.idle_refused=0,False
        peer.completed,peer.lock=threading.Event(),threading.Lock()
        provider="deepseek" if mode=="vad" else "openai"
        cfg=home/"settings.toml"
        live={"live":"gpt-live-1.2","vad":"deepseek"}.get(mode,"")
        config=settings(provider,peer.server_port,live).replace("hedge_ms=15000","hedge_ms=0")
        env=dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin",LANG="en_US.UTF-8",HOME=d,TMPDIR=d,
                 SAYHAND_HOME=d,SAYHAND_FAKE_TOKEN=TOKEN,SAYHAND_AUDIO_FILES_ONLY="1",
                 SAYHAND_TEST_AUDIO=TEST_AUDIO)
        args=[CANDIDATE,"run","--config",cfg,"--sim",home/"sim.json","--once","48","--wav",home/"sample.wav"]
        worker=threading.Thread(target=peer.serve_forever,args=(.05,),daemon=True)
        worker.start()
        log=dest/(label+".log")
        with log.open("wb") as output,audio_socket(peer) as audio_url:
            if mode=="stream":
                config=config.replace('streaming_model=""',f'''streaming_model="gpt-live-transcribe"
url="{audio_url}"
key_env="SAYHAND_TEST_AUDIO"''')
            if mode=="live":
                config+=f'''
[live]
watch=false
url="{audio_url}"
key_env="SAYHAND_TEST_AUDIO"
open_apps=false
'''
            cfg.write_text(config)
            start=time.monotonic()
            proc=subprocess.Popen(args,env=env,cwd=home,stdout=output,stderr=output,stdin=subprocess.DEVNULL)
            try:
                while proc.poll() is None and not peer.completed.wait(.05) and time.monotonic()-start<60:pass
                if proc.poll() is None:
                    time.sleep(.7)
                    proc.send_signal(signal.SIGINT)
                proc.wait(timeout=12)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
                peer.shutdown()
                worker.join(timeout=5)
                with peer.lock:pass
        events=[json.loads(line) for f in sorted((home/"logs-test").glob("run-*.jsonl"))
                for line in f.read_text().splitlines() if line.strip()]
        assert all(t not in log.read_text(errors="replace") and t not in str(events) for t in (TOKEN,TEST_AUDIO))
        moves=[e.get("to") for e in events if e["ev"]=="sim"]
        calls=[e["action"].split("(")[0] for e in events if e["ev"]=="call"]
        expected_connections={"live":1,"stream":2}.get(mode,0)
        audio_ok=(peer.connections==expected_connections and peer.idle_refused==(mode=="stream")
                  and (not expected_connections or (len(peer.clips)==1 and peer.clips[0].get("frames",0)>1)))
        ok=(audio_ok and not peer.errors and proc.returncode==0 and peer.completed.is_set() and moves==expected
            and calls==(["click","done"] if kind=="unique" else ["done"])
            and len(peer.decisions)==1 and peer.decisions[0]["heard"]==text
            and peer.decisions[0]["verdict"]==kind
            and (mode!="live" or sum(e["ev"]=="decision" for e in events)==1)
            and any(e["ev"]=="start" and e["execute"] is False for e in events))
        timing=hold_report(events) if mode in ("hold","stream") else None
        if timing is not None:ok=ok and timing["one_release_one_submission"]
        result=dict(case=case,mode=mode,expected=text,kind=kind,exit=proc.returncode,ok=ok,hold=timing,
            audio_connections=peer.connections,idle_refused=peer.idle_refused,
            clips=peer.clips,decisions=peer.decisions,errors=peer.errors,calls=calls,layout=labels,
            wanted=expected,transitions=moves,disconnects=peer.disconnects)
        (dest/(label+".json")).write_text(json.dumps(dict(result,events=events),ensure_ascii=False,indent=2))
        print(label,"OK" if ok else "FAILED",kind,peer.clips,moves,peer.connections,peer.errors[:3],flush=True)
        return result

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out",required=True,type=Path)
    ap.add_argument("--modes",choices=MODES,nargs="+",default=MODES)
    ap.add_argument("--cases",nargs="+",type=int,choices=range(1,12),default=range(1,12))
    args=ap.parse_args()
    if not __debug__:raise RuntimeError("Assertions required")
    os.environ["VECLIB_MAXIMUM_THREADS"]="1"
    os.umask(0o077)
    dest=args.out.resolve()
    dest.mkdir(parents=True,exist_ok=False)
    with tempfile.TemporaryDirectory(dir=dest) as tmp:
        base=Path(tmp)
        helper=base/"vision"
        subprocess.run(["xcrun","clang","-O1","-Wall","-Wextra","-fobjc-arc","-mmacosx-version-min=14.0",
                        "-framework","AppKit","-framework","Vision",ROOT/"scripts/vision-text.m","-o",helper],check=True)
        decoder=Recognizer(base)
        try:
            # Initialize Vosk's acoustic caches without any command or target.
            # The client still enforces its normal five-second commit timeout.
            with decoder.stream() as (append,finish):
                append(bytes(48000))
                assert not finish()
            cases=[trial(dest,helper,decoder,case,mode) for mode in args.modes for case in args.cases]
        finally:decoder.close()
    result=dict(sha256=hashlib.sha256(CANDIDATE.read_bytes()).hexdigest(),asr=MODEL,
                synthetic_voice=True,simulated=True,ocr="Apple Vision",natural_language_model=False,
                paid_requests=0,passed=sum(row["ok"] for row in cases),cases=cases,
                failed=[(r["mode"],r["case"]) for r in cases if not r["ok"]])
    (dest/"summary.json").write_text(json.dumps(result,ensure_ascii=False,indent=2))
    if result["failed"]:raise SystemExit(1)

if __name__=="__main__":main()
