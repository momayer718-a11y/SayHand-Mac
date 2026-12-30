#!/usr/bin/env python3
"""Exercise the release CLI's active audio transport for 20 consecutive sessions.

A local WebSocket peer monitors 40 ms PCM packets and triggers a scripted
transcript and duplicate decisions after each burst of synthetic speech. A
separate loopback service supplies the click and completion. Tests use a
generated WAV and simulated pixels only. No remote service or real input.
"""
import argparse
import base64
import hashlib
import http.server
import json
import math
import os
from pathlib import Path
import signal
import statistics
import subprocess
import tempfile
import threading
import time
import wave
from websockets.sync.server import serve

from fixture_suite import COMMAND
from offline_run import LocalModel, ROOT, TOKEN, switching_windows
from practice_suite import settings

AUDIO_KEY="sayhand-local-stream-fixture"
FRAMES_PER_S=25

def generate(work,gap,count):
    short=work/"phrase.wav"
    subprocess.run(["/usr/bin/say","-v","Tingting","-r","215","-o",short,
                    "--file-format=WAVE","--data-format=LEI16@24000",COMMAND],check=True,timeout=45)
    with wave.open(str(short)) as inp:
        assert (inp.getframerate(),inp.getnchannels(),inp.getsampwidth())==(24000,1,2)
        pcm=inp.readframes(inp.getnframes())
    assert 10000<len(pcm)<4*48000 and any(pcm)
    # A quiet (-76 dBFS) input between phrases. Digital zero for more than
    # ten seconds means a muted microphone to the real level meter.
    quiet=(b"\x05\x00"*50+b"\xfb\xff"*50)*(240*gap)
    segment=quiet[:48000]+pcm+quiet[48000+len(pcm):]
    assert len(segment)==gap*48000
    path=work/"loop.wav"
    with wave.open(str(path),"wb") as out:
        out.setparams((1,2,24000,0,"NONE","not compressed"))
        for _ in range(count):out.writeframesraw(segment)
    return path

class Live:
    def __init__(self,visual):
        self.visual=visual
        self.frames=self.connections=self.starts=self.closes=0
        self.pulses=[]
        self.done=threading.Event()
        self.errors=[]
        self.gaps=[]
        self.last=None
    def __call__(self,conn):
        self.connections+=1
        try:
            self.receive(conn)
        except Exception as exc:
            self.errors.append(type(exc).__name__)
        finally:
            self.done.set()
    def receive(self,conn):
        assert conn.request.path=="/v1/live/sessions"
        assert conn.request.headers["Authorization"]=="Bearer "+AUDIO_KEY
        start=json.loads(conn.recv(timeout=16))
        assert start["type"]=="session.start"
        session=start["session"]
        assert session["store"] is False and session["model"]=="gpt-live-1.2"
        assert session["audio"]["format"]==dict(type="audio/pcm",rate=24000)
        def emit(kind,**payload):conn.send(json.dumps(dict(type=kind,**payload)))
        self.starts+=1
        emit("session.started")
        last_active=-1
        first_active=-1
        active=0
        for raw in conn:
            packet=json.loads(raw)
            if packet["type"]=="session.close":
                self.closes+=1
                emit("session.closed",usage=dict(seconds=self.frames/FRAMES_PER_S))
                return
            assert packet["type"]=="session.input_audio.append",packet["type"]
            data=base64.b64decode(packet["audio"],validate=True)
            assert len(data)==1920
            self.frames+=1
            now=time.monotonic()
            if self.last is not None:self.gaps.append((now-self.last)*1000)
            self.last=now
            if any(6<=v<250 for v in data[1::2]):
                if first_active<0:first_active=self.frames
                active+=1
                last_active=self.frames
            if first_active<0 or self.frames-last_active<15:continue
            assert active>=10
            v=self.visual
            with v.cv:
                assert v.completed==v.requests
                v.start_at=v.requests
                v.turn+=1
                turn=v.turn
            self.pulses.append(dict(frame=first_active,last=last_active,active=active,sent_at=self.frames))
            first_active=-1
            active=0
            item=f"command-{turn}"
            emit("session.input_transcript.delta",event_id=item,delta=COMMAND,end_ms=last_active*40)
            answers=[dict(name=n,probability=1.0) for n in ("addressed","actionable")]
            for _ in range(2):
                emit("decision.event",source_event_id=item,event=dict(decision=dict(answers=answers)))

def timing(values):
    data=sorted(values)
    return dict(p50=round(statistics.median(data),3),p95=round(data[math.ceil(.95*len(data))-1],3),
                maximum=round(data[-1],3))

def evaluate(events,turns,alternate=False):
    assert events[0]["ev"]=="start" and events[0]["execute"] is False and events[-1]["ev"]=="exit"
    assert not any(e["ev"] in ("ears_error","live_error","mistake","trouble") for e in events)
    assert all(e["overruns"]==0 for e in events if e["ev"]=="mic_level")
    assert sum(e["ev"]=="ears_up" for e in events)==1
    cuts=[i for i,e in enumerate(events) if e["ev"]=="heard"]+[len(events)]
    assert len(cuts)==turns+1,cuts
    delay=[]
    redraws=0
    for index,(i,j) in enumerate(zip(cuts,cuts[1:])):
        def group(name):return [e for e in events[i:j] if e["ev"]==name]
        assert len(group("decision"))==1
        calls=group("call")
        assert [e["action"] for e in calls]==["click(998, 1054)","done"]
        move,=group("sim")
        target="desktop" if alternate and index%2 else "browser"
        assert move["action"]=="click" and move["to"]==target
        if alternate:assert move["from"]!=target
        step,=group("step")
        assert step["result"].startswith("Done")
        asks=group("ask")
        n=len(group("picture_outdated"))
        assert [e["why"] for e in asks]==["speech","next step"]+["screen"]*n
        assert [e["id"] for e in group("given_up")]==[e["id"] for e in asks[1:-1]]
        assert [e["id"] for e in calls]==[asks[0]["id"],asks[-1]["id"]]
        assert [e["id"] for e in group("answered")]==[asks[0]["id"],asks[-1]["id"]]
        redraws+=n
        delay.append(move["t"]-events[i]["t"])
    return delay,redraws

def session(exe,root,audio,index,seconds,gap,delay_ms,alternate):
    folder=root/f"run-{index:02d}"
    folder.mkdir()
    turns=seconds//gap
    with tempfile.TemporaryDirectory(dir=folder) as tmp, \
         http.server.ThreadingHTTPServer(("127.0.0.1",0),LocalModel) as visual:
        home=Path(tmp).resolve()
        visual.requests=visual.completed=visual.images=visual.start_at=visual.turn=0
        visual.delay_ms=delay_ms
        visual.cv=threading.Condition()
        visual.answered={}
        visual.abandoned=set()
        visual.launch=index
        visual.trace=folder/"requests.jsonl"
        live=Live(visual)
        with serve(live,"127.0.0.1",0,compression=None,close_timeout=4) as socket:
            cfg=home/"settings.toml"
            url=f"http://127.0.0.1:{socket.socket.getsockname()[1]}/v1"
            cfg.write_text(settings("openai",visual.server_port,"gpt-live-1.2").replace(
                "hedge_ms=15000","hedge_ms=0")+f'''
[live]
watch=false
url="{url}"
key_env="SAYHAND_TEST_AUDIO"
open_apps=false
''')
            env=dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin",HOME=tmp,TMPDIR=tmp,LANG="en_US.UTF-8",
                     SAYHAND_HOME=tmp,SAYHAND_FAKE_TOKEN=TOKEN,SAYHAND_TEST_AUDIO=AUDIO_KEY,
                     SAYHAND_AUDIO_FILES_ONLY="1")
            threads=[threading.Thread(target=socket.serve_forever,daemon=True),
                     threading.Thread(target=visual.serve_forever,args=(.05,),daemon=True)]
            for thread in threads:thread.start()
            sim=switching_windows(home) if alternate else ROOT/"testdata/sim/sim.json"
            cmd=[exe,"run","--config",cfg,"--sim",sim,
                 "--wav",audio,"--once",str(seconds+30)]
            log=folder/"session.log"
            with log.open("wb") as out:
                began=time.monotonic()
                p=subprocess.Popen(cmd,cwd=home,env=env,stdin=subprocess.DEVNULL,stdout=out,stderr=out)
                metrics=[]
                try:
                    while p.poll() is None:
                        age=time.monotonic()-began
                        if age>seconds+60:raise TimeoutError("Audio test failed to stop")
                        if age>=5 and (not metrics or age-metrics[-1]["elapsed"]>=15):
                            sample=subprocess.run(["/bin/ps","-p",str(p.pid),"-o","rss=,%cpu="],capture_output=True,text=True)
                            if sample.returncode==0 and sample.stdout.strip():
                                rss,cpu=sample.stdout.split()
                                row=dict(elapsed=round(age,2),rss_mib=round(int(rss)/1024,2),cpu_pct=float(cpu),
                                         packets=live.frames,commands=len(live.pulses),requests=visual.requests)
                                metrics.append(row)
                                with (folder/"metrics.jsonl").open("a") as f:f.write(json.dumps(row)+"\n")
                        try:p.wait(timeout=1)
                        except subprocess.TimeoutExpired:pass
                    live.done.wait(timeout=6)
                finally:
                    if p.poll() is None:
                        p.send_signal(signal.SIGINT)
                        try:p.wait(timeout=10)
                        except subprocess.TimeoutExpired:p.kill();p.wait()
                    socket.shutdown()
                    visual.shutdown()
                    for thread in threads:thread.join(timeout=3)
            elapsed=time.monotonic()-began
        events=[json.loads(line) for path in sorted((home/"logs-test").glob("run-*.jsonl"))
                for line in path.read_text().splitlines() if line.strip()]
        output=log.read_text(errors="replace")
        assert all(t not in output and t not in str(events) for t in (TOKEN,AUDIO_KEY))
        (folder/"events.json").write_text(json.dumps(events,ensure_ascii=False,indent=2))
        result=dict(index=index,seconds=seconds,elapsed=round(elapsed,3),exit=p.returncode,forced_reply_delay_ms=delay_ms,
                    alternating=alternate,
                    connections=live.connections,starts=live.starts,closes=live.closes,errors=live.errors,
                    packets=live.frames,commands=len(live.pulses),pulses=live.pulses,requests=visual.requests,
                    images=visual.images,completed=output.count("✓ 完成"),clicks=output.count("→ 点击"))
        path=folder/"result.json"
        path.write_text(json.dumps(result,indent=2))
        assert result["exit"]==0 and not live.errors and live.done.is_set(),result
        assert live.connections==live.starts==live.closes==1,result
        assert live.frames>=seconds*FRAMES_PER_S and elapsed>=seconds
        assert turns==result["commands"]==result["completed"]==result["clicks"]
        assert visual.requests>=2*turns and visual.completed==visual.requests
        assert visual.images>=turns and "未执行" not in output
        delay,redraws=evaluate(events,turns,alternate)
        assert 0<=visual.requests-2*turns<=redraws
        result.update(simulated_heard_to_click_ms=delay,packet_gap_ms=timing(live.gaps),stale=redraws,
                      rss_peak_mib=max(x["rss_mib"] for x in metrics),rss_median_mib=statistics.median(x["rss_mib"] for x in metrics))
        path.write_text(json.dumps(result,indent=2))
        return result

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary",type=Path,default=ROOT/"dist/sayhand")
    p.add_argument("--out",required=True,type=Path)
    p.add_argument("--seconds",type=int,default=720)
    p.add_argument("--interval",type=int,default=30)
    p.add_argument("--cycles",type=int,default=20)
    p.add_argument("--delay-second-ms",type=int,default=0,help="delay the post-click check on each turn")
    p.add_argument("--mix-windows",action="store_true",help="switch windows on every utterance in odd-numbered sessions")
    a=p.parse_args()
    if not 0<=a.delay_second_ms<=2500:
        p.error("Expected a delay between 0 and 2500 ms")
    if not __debug__ or not (10<=a.interval<=60 and a.interval<=a.seconds<=900 and 1<=a.cycles<=30 and not a.seconds%a.interval):
        p.error("Expected an integer number of intervals in each 10 to 900 second session")
    os.umask(0o077)
    exe=a.binary.resolve(strict=True)
    binary=hashlib.sha256(exe.read_bytes()).hexdigest()
    assert binary==hashlib.sha256((ROOT/"dist/sayhand").read_bytes()).hexdigest()
    out=a.out.resolve()
    out.mkdir(parents=True,exist_ok=False)
    rows=[]
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        audio=generate(Path(tmp),a.interval,a.seconds//a.interval)
        for i in range(1,a.cycles+1):
            r=session(exe,out,audio,i,a.seconds,a.interval,a.delay_second_ms,a.mix_windows and i%2==1)
            rows.append(r)
            print("PASS",i,r["elapsed"],"packets",r["packets"],"clicks",r["clicks"],"closes",r["closes"],flush=True)
    assert hashlib.sha256(exe.read_bytes()).hexdigest()==binary
    result=dict(sha256=binary,paid_requests=0,local_only=True,synthetic=True,continuous_screen=False,
                forced_reply_delay_ms=a.delay_second_ms,stale=sum(r["stale"] for r in rows),
                alternating_sessions=sum(r["alternating"] for r in rows),
                alternating_stale=sum(r["stale"] for r in rows if r["alternating"]),
                session_seconds=a.seconds,interval=a.interval,cycles=len(rows),
                source_seconds=a.seconds*a.cycles,elapsed=round(sum(r["elapsed"] for r in rows),2),
                packets=sum(r["packets"] for r in rows),commands=sum(r["commands"] for r in rows),
                clicks=sum(r["clicks"] for r in rows),closed_sessions=sum(r["closes"] for r in rows),
                requests=sum(r["requests"] for r in rows),rss_peak_mib=max(r["rss_peak_mib"] for r in rows),
                longest_packet_gap_ms=max(r["packet_gap_ms"]["maximum"] for r in rows),
                simulated_heard_to_click_ms=timing([d for r in rows for d in r["simulated_heard_to_click_ms"]]))
    (out/"summary.json").write_text(json.dumps(result,indent=2))
    print("LISTENING OK",result)

if __name__=="__main__":main()
