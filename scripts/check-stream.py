#!/usr/bin/env python3
"""Test the shipped audio WebSocket client against local, scripted peers.

The fixture uses generated speech, two independent dummy credentials and a
simulated display. Neither the microphone nor external endpoints are used.
Requires websockets 16.0 (test tools only).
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
import wave
from websockets.sync.server import serve
from websockets.exceptions import ConnectionClosed

from fixture_suite import COMMAND, Fixture, plan
from hold_timing import hold_report
from offline_run import TOKEN, ROOT

AUDIO_KEY = "offline-audio-placeholder"
CASES = ("hold", "hold-partial", "hold-interrupted", "live", "live-stale", "live-negative", "live-denied")

def say(work):
    path=work/"phrase.wav"
    subprocess.run(["/usr/bin/say","-o",path,"-v","Tingting","-r","220",
                    "--file-format=WAVE","--data-format=LEI16@24000",COMMAND+"。"],check=True,timeout=40)
    with wave.open(str(path)) as w:
        assert (w.getnchannels(),w.getframerate(),w.getsampwidth())==(1,24000,2)
        pcm=w.readframes(w.getnframes())
    with wave.open(str(path),"wb") as w:
        w.setparams((1,2,24000,0,"NONE",""))
        w.writeframes(pcm+bytes(960*2*25))
    return path

class Peer:
    def __init__(self,case):
        self.case=case
        self.error=[]
        self.chunks=self.connections=self.deltas=self.decisions=0
        self.audio=bytearray()
        self.commits=0
        self.drop=False
        self.replayed=False
        self.first=None
        self.finished=threading.Event()
        self.injected=False

    def __call__(self,conn):
        self.connections+=1
        try:
            assert conn.request.headers["Authorization"]=="Bearer "+AUDIO_KEY
            if self.case.startswith("hold"):
                self.hold(conn)
            else:
                self.live(conn)
        except ConnectionClosed:
            pass
        except Exception as e:
            self.error.append(type(e).__name__)
        finally:
            self.finished.set()

    def read_audio(self,e):
        self.chunks+=1
        data=base64.b64decode(e["audio"],validate=True)
        assert data and len(data)%2==0
        self.audio.extend(data)

    def hold(self,c):
        assert c.request.path=="/v1/realtime?intent=transcription"
        start=json.loads(c.recv(timeout=12))
        assert start["type"]=="session.update"
        options=start["session"]["audio"]["input"]
        assert options["format"]==dict(type="audio/pcm",rate=24000)
        assert options["transcription"]["model"]=="gpt-live-transcribe"
        item="phrase"
        for msg in c:
            e=json.loads(msg)
            if e["type"]=="input_audio_buffer.append":
                self.read_audio(e)
                if self.chunks==1 and self.case=='hold-interrupted':
                    self.drop=True
                    self.first=self.audio[:]
                    self.audio.clear()
                    c.close(1011,"test interruption")
                    return
                if self.drop and self.first and len(self.audio)>=len(self.first):
                    self.replayed = self.audio.startswith(self.first)
                if self.chunks==8 and self.case=="hold-partial":
                    c.send(json.dumps(dict(type="conversation.item.input_audio_transcription.delta",
                                           delta=COMMAND[:4],item_id=item)))
                    self.deltas+=1
                if self.chunks==40:
                    c.send(json.dumps(dict(type="conversation.item.input_audio_transcription.delta",
                                           delta=COMMAND[4:] if self.case=="hold-partial" else COMMAND,item_id=item)))
                    self.deltas+=1
            elif e["type"]=="input_audio_buffer.commit":
                assert self.audio
                c.send(json.dumps(dict(type="input_audio_buffer.committed",item_id=item)))
                for ident,word in [("earlier","丢弃的上一段"),(item,COMMAND)]:
                    c.send(json.dumps(dict(type="conversation.item.input_audio_transcription.completed",
                                           transcript=word,item_id=ident)))
                self.injected=True
                self.commits+=1

    def live(self,c):
        assert c.request.path=="/v1/live/sessions"
        start=json.loads(c.recv(timeout=12))
        assert start["type"]=="session.start"
        session=start["session"]
        assert session["store"] is False and session["model"]=="gpt-live-1.2"
        assert session["audio"]["format"]==dict(type="audio/pcm",rate=24000)
        def emit(kind,**fields):
            c.send(json.dumps(dict(type=kind,**fields)))
        if self.case=="live-denied":
            self.injected=True
            emit("error",error=dict(code="invalid_api_key",message="Unauthorised "+AUDIO_KEY))
            return
        emit("session.started")
        for msg in c:
            e=json.loads(msg)
            if e["type"]=="session.input_audio.append":
                self.read_audio(e)
                if self.chunks==10:
                    emit("session.input_transcript.delta",event_id="line-1",delta=COMMAND,end_ms=400)
                    self.deltas+=1
                    for source in (["earlier"] if self.case=="live-stale" else ["line-1","line-1"]):
                        answers=[dict(name=n,probability=0.0 if self.case=="live-negative" else 1.0) for n in ("addressed","actionable")]
                        emit("decision.event",source_event_id=source,event=dict(decision=dict(answers=answers)))
                        self.decisions+=1
                    self.injected=True
            elif e["type"]=="session.close":
                emit("session.closed",usage=dict(seconds=self.chunks*.04))
                return

def run(case,exe,root,wav):
    peer=Peer(case)
    with serve(peer,"127.0.0.1",0,compression=None,close_timeout=2) as socket, \
         http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture) as visual, \
         tempfile.TemporaryDirectory(dir=root) as temp:
        visual.case="sim"
        visual.steps=plan("sim")
        # Partial words are HUD-only. No speculative model request should
        # consume an extra response before the user releases the key.
        visual.images=[]
        visual.heard=False
        visual.recordings=[]
        visual.finish=threading.Event()
        threading.Thread(target=socket.serve_forever,daemon=True).start()
        threading.Thread(target=lambda:visual.serve_forever(0.05),daemon=True).start()
        home=Path(temp).resolve()
        url=f'http://127.0.0.1:{socket.socket.getsockname()[1]}/v1'
        vurl=f'http://127.0.0.1:{visual.server_port}/v1'
        config=home/"settings.toml"
        live="gpt-live-1.2" if case.startswith("live") else ""
        config.write_text(f'''[app]
proxy="none"
[model]
provider="openai"
quick=false
session=false
hedge_ms=0
film=false
[provider.openai]
url="{vurl}"
auth="api_key"
key_env="SAYHAND_FAKE_TOKEN"
live="{live}"
small_height=0
twice=false
second_look=false
ahead=false
plain_after_ms=0
[transcribe.openai]
url="{url}"
key_env="SAYHAND_TEST_AUDIO"
streaming_model="gpt-live-transcribe"
[live]
watch=false
url="{url}"
key_env="SAYHAND_TEST_AUDIO"
open_apps=false
[session]
away_s=0
[budget]
total_usd=10.0
[log]
text=false
dir="logs-test"
''')
        env=dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin",HOME=temp,TMPDIR=temp,LANG="en_US.UTF-8",
                 SAYHAND_HOME=temp,SAYHAND_FAKE_TOKEN=TOKEN,SAYHAND_AUDIO_FILES_ONLY="1",
                 SAYHAND_TEST_AUDIO=AUDIO_KEY)
        cmd=[exe,"run","--config",config,"--sim",ROOT/"testdata/sim/sim.json",
             "--wav",wav,"--once","12"]
        start=time.monotonic()
        reject=case in ("live-stale","live-negative","live-denied")
        out=root/(case+".log")
        with out.open("wb") as file:
            proc=subprocess.Popen(cmd,cwd=ROOT,env=env,stdin=subprocess.DEVNULL,stdout=file,stderr=file)
            try:
                while proc.poll() is None and time.monotonic()-start<18:
                    if visual.finish.wait(.05):
                        time.sleep(1)
                        break
                    if reject and peer.injected and time.monotonic()-start>5:
                        break
                if proc.poll() is None:
                    proc.send_signal(signal.SIGINT)
                proc.wait(timeout=10)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()
                visual.shutdown()
                socket.shutdown()
        events=[json.loads(s) for p in (home/"logs-test").glob("run-*.jsonl")
                for s in p.read_text().splitlines() if s.strip()]
        log=out.read_text()
        assert all(k not in log and k not in str(events) for k in (TOKEN,AUDIO_KEY)), "test credential disclosure"
        moves=[e.get("to") for e in events if e["ev"]=="sim" and e.get("to")]
        result=dict(scenario=case,exit=proc.returncode,connections=peer.connections,
                    frames=peer.chunks,commits=peer.commits,replayed=peer.replayed,pcm_bytes=len(peer.audio),deltas=peer.deltas,decisions=peer.decisions,
                    moves=moves,vision_requests=len(visual.images),heard=visual.heard,errors=peer.error,
                    injected=peer.injected,ms=round(1000*(time.monotonic()-start)))
        if case.startswith("hold"):
            result["hold"]=hold_report(events)
        (root/(case+".json")).write_text(json.dumps(dict(result,events=events),ensure_ascii=False,indent=2))
        assert events and all(e.get("execute") is not True for e in events)
        assert peer.injected and not peer.error and peer.connections>=1,result
        if case!="live-denied":
            assert peer.audio and any(peer.audio) and peer.deltas==(2 if case=="hold-partial" else 1),result
        if reject:
            if case=="live-negative":
                assert "非指令" in log or "not a command" in log.lower(),result
            if case=="live-denied":
                assert "[key]" in log and peer.chunks==0,result
            else:
                assert peer.decisions>=1 and peer.chunks>=10,result
            assert not moves and not visual.images and "✓ 完成" not in log,result
        else:
            if case=="live":
                assert peer.decisions==2 and peer.connections==1,result
            if case=="hold-interrupted":
                assert peer.connections==2 and peer.drop and peer.replayed,result
            if case.startswith("hold"):
                assert peer.commits==1,result
                assert result["hold"]["one_release_one_submission"],result
                assert result["hold"]["preview_while_held"],result
                assert not any(e.get("ev")=="said_so_far" for e in events),result
            assert visual.heard and visual.finish.is_set() and moves==["browser"],result
            assert proc.returncode==0 and sum(visual.images)>0 and log.count("✓ 完成")==1,result
        return result

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary",type=Path,default=ROOT/"dist/sayhand")
    ap.add_argument("--out",type=Path,required=True)
    ap.add_argument("--cases",nargs="+",choices=CASES,default=CASES)
    opt=ap.parse_args()
    os.umask(0o077)
    exe=opt.binary.resolve(strict=True)
    out=opt.out.resolve()
    out.mkdir(parents=True,exist_ok=False)
    wav=say(out)
    result=dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),passed=[],failed=[],paid_requests=0)
    for case in opt.cases:
        try:
            row=run(case,exe,out,wav)
            print("OK",row,flush=True)
            result["passed"].append(row)
        except Exception as e:
            result["failed"].append(case)
            print("FAIL",case,repr(e),flush=True)
    (out/"summary.json").write_text(json.dumps(result,indent=2))
    if result["failed"]: raise SystemExit(1)
if __name__=="__main__":
    main()
