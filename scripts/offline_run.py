"""End-to-end simulation with a local, deterministic streaming model.

No credentials, microphone, desktop data, hardware events or remote requests.
The long run keeps one real optimized engine process alive all the way through.
"""
import argparse
import hashlib
import http.server
import json
import math
import statistics
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
TOKEN = "sayhand-mock-offline-test-token"
def message(n,first):
    # A click on the simulated taskbar, then a completed turn.
    name, args = ("act", {"steps":[{"do":"click","x":998,"y":1054,"target":"test","small":False}]}) if first else ("done", {})
    return stream(n,name,args)

def stream(n,name,args):
    result = {"type":"function_call","name":name,"id":f"fc_{n}","call_id":f"call_{n}","arguments":""}
    out = [{"type":"response.created","response":{"id":f"resp_{n}"}},
           {"type":"response.output_item.added","output_index":0,"item":result},
           {"type":"response.function_call_arguments.delta","item_id":result["id"],"output_index":0,"delta":json.dumps(args)},
           {"type":"response.function_call_arguments.done","item_id":result["id"],"output_index":0,"arguments":json.dumps(args)},
           {"type":"response.output_item.done","output_index":0,"item":dict(result,arguments=json.dumps(args))},
           {"type":"response.completed","response":{"id":f"resp_{n}","service_tier":"fast","usage":{"input_tokens":1,"output_tokens":1}}}]
    return ''.join("data: "+json.dumps(e)+"\n\n" for e in out).encode()

class LocalModel(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):
        pass
    def do_POST(self):
        assert self.path == "/v1/responses",self.path
        assert self.headers.get("Authorization") == "Bearer "+TOKEN
        size=int(self.headers["Content-Length"])
        assert 0<size<40_000_000
        request=json.loads(self.rfile.read(size))
        assert request.get("stream") is True
        inputs=request["input"]
        count=sum(1 for i in inputs if isinstance(i.get("content"),list) for c in i["content"] if c.get("type")=="input_image")
        with self.server.cv:
            self.server.requests+=1
            self.server.images+=count
            seq=self.server.requests
            track=hasattr(self.server,"trace")
            call=seq-self.server.start_at if track else seq
            if track:
                with self.server.trace.open("a") as trace:
                    trace.write(json.dumps(dict(launch=self.server.launch,turn=self.server.turn,call=call,seq=seq,
                                                received=time.monotonic(),images=count,body_bytes=size,
                                                model=request.get("model"))) + "\n")
        # The simulator switches windows after 350 ms. A request for the old
        # picture may be abandoned. A replacement must see the completed step,
        # never a second click determined by parity of the global request id.
        payload=message(seq,call==1)
        if track and call==2 and self.server.delay_ms:
            time.sleep(self.server.delay_ms/1000)
        try:
            self.send_response(200)
            self.send_header("Content-Type","text/event-stream")
            self.send_header("Content-Length",str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError):
            if not track or call==1: raise
            with self.server.cv:
                self.server.abandoned.add(seq)
                self.server.cv.notify_all()
            return
        with self.server.cv:
            if track:
                self.server.answered[seq]=time.monotonic()
            self.server.completed=max(self.server.completed,seq)
            self.server.cv.notify_all()

def audit_events(path,rounds,samples,alternate=False):
    groups={}
    for line in path.read_text().splitlines():
        entry=json.loads(line)
        groups.setdefault(entry["launch"],[]).append(entry)
    assert set(groups)==set(range(1,rounds+1))
    refreshed=0
    for launch,events in groups.items():
        assert events[0]["ev"]=="start" and events[0]["execute"] is False
        assert events[-1]["ev"]=="exit"
        starts=[i for i,e in enumerate(events) if e["ev"]=="said"]+[len(events)]
        rows=[s for s in samples if s["launch"]==launch]
        assert len(starts)==len(rows)+1
        for row,i,j in zip(rows,starts,starts[1:]):
            turn=events[i:j]
            def kind(name):return [e for e in turn if e["ev"]==name]
            sim=kind("sim")
            steps=kind("step")
            target="desktop" if alternate and not row["turn"]%2 else "browser"
            assert len(sim)==1 and sim[0]["to"]==target and sim[0]["action"]=="click",row
            if alternate: assert sim[0]["from"] != target,row
            assert len(steps)==1 and steps[0]["result"].startswith("Done"),row
            assert [e["action"] for e in kind("call")]==["click(998, 1054)","done"],row
            redraws=len(kind("picture_outdated"))
            assert len(kind("given_up"))==redraws,row
            asks=kind("ask")
            assert len(asks)==2+redraws and 2<=row["calls"]<=len(asks),row
            assert [e["why"] for e in asks]==["speech","next step"]+["screen"]*redraws,row
            # An invalidated frame may be discarded while the image is still
            # being encoded. In that case no HTTP request reaches the peer.
            ids=[e["id"] for e in asks]
            assert len(set(ids))==len(ids)
            assert [e["id"] for e in kind("given_up")]==ids[1:-1],row
            for ev in ("call","answered"):
                assert [e["id"] for e in kind(ev)]==[ids[0],ids[-1]],row
            refreshed+=redraws
    return refreshed

def switching_windows(home):
    # Same visual assets and coordinate as sim.json. Both directions change
    # the foreground state, even after 4 hours in the same process.
    target=home/"two-windows.json"
    states={}
    for old,new in (("browser","desktop"),("desktop","browser")):
        frame=ROOT/"testdata"/"sim"/(old+".png")
        rule={"do":"click","box":[988,1036,1028,1076],"to":new,"delay_ms":350}
        states[old]=dict(image=str(frame),on=[rule])
    target.write_text(json.dumps(dict(start="desktop",states=states)))
    return target

def run(exe,seconds,interval,report,sim,rounds=1,delay_ms=0,require_refresh=False,alternate=False):
    exe=exe.absolute()
    report.mkdir(parents=True,exist_ok=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1",0),LocalModel) as server:
        server.requests=server.completed=server.images=0
        server.cv=threading.Condition()
        server.answered={}
        server.abandoned=set()
        server.delay_ms=delay_ms
        server.start_at=server.turn=0
        server.trace=report/"requests.jsonl"
        threading.Thread(target=server.serve_forever,daemon=True).start()
        start=time.monotonic()
        if (report/"offline.log").exists():
            raise RuntimeError(f"Report folder already used: {report}")
        path=report/"metrics.jsonl"
        digest=hashlib.sha256(exe.read_bytes()).hexdigest()
        samples=[]
        usage=[]
        for rnd in range(rounds):
            server.launch=rnd+1
            with tempfile.TemporaryDirectory(dir=report) as tmp:
                home=Path(tmp).resolve()
                config=home/"settings.toml"
                config.write_text(f"""[app]
proxy="none"
[model]
provider="openai"
session=false
quick=false
hedge_ms=0
film=true
[provider.openai]
url="http://127.0.0.1:{server.server_port}/v1"
auth="api_key"
key_env="SAYHAND_FAKE_TOKEN"
live=""
small_height=0
[session]
away_s=0
[budget]
total_usd=10.0
[log]
dir="isolated-logs"
text=false
""")
                env={"PATH":"/usr/bin:/bin:/usr/sbin:/sbin","SAYHAND_HOME":str(home),
                     "SAYHAND_FAKE_TOKEN":TOKEN,"SAYHAND_AUDIO_FILES_ONLY":"1","HOME":str(home),"TMPDIR":str(home),"LANG":"en_US.UTF-8"}
                scene=switching_windows(home) if alternate else sim
                cmd=[str(exe),"run","--config",str(config),"--sim",str(scene.resolve()),"--sim-stdin","--start"]
                log=report/"offline.log"
                with log.open("ab") as out:
                    p=subprocess.Popen(cmd,cwd=ROOT,stdout=out,stderr=out,stdin=subprocess.PIPE,env=env)
                    try:
                        deadline=time.monotonic()+seconds
                        turns=0
                        while True:
                            with server.cv:
                                before=server.requests
                                server.start_at=before
                                server.turn=turns+1
                            t=time.monotonic()
                            if p.poll() is not None:
                                raise RuntimeError(f"Premature exit {p.returncode}, see {log}")
                            p.stdin.write(f"在模拟窗口单击测试目标 {rnd}-{turns}。\n".encode())
                            p.stdin.flush()
                            # Wait for the CLI to acknowledge the decision it actually used.
                            # Counting a write to a closed connection is not sufficient.
                            while p.poll() is None and time.monotonic()-t<20:
                                if log.read_bytes().count("✓ 完成".encode()) >= len(samples)+1:break
                                time.sleep(.035)
                            assert log.read_bytes().count("✓ 完成".encode())==len(samples)+1,log
                            time.sleep(.3)
                            with server.cv:
                                last=server.requests
                                assert last>=before+2 and last==server.completed,(last,before,log)
                                first_ms=round(1000*(server.answered[before+1]-t))
                                final_ms=round(1000*(server.answered[last]-t))
                            turns+=1
                            perf=subprocess.check_output(["/bin/ps","-o","rss=,%cpu=,time=","-p",str(p.pid)]).decode().split()
                            cpu=0.
                            for value in perf[2].split(":"):
                                cpu = 60*cpu + float(value)
                            sample=dict(elapsed=round(time.monotonic()-start,2),pid=p.pid,launch=rnd+1,turn=turns,
                                        requests=server.requests,images=server.images,rss_mib=round(int(perf[0])/1024,2),
                                        cpu_pct=float(perf[1]),cpu_seconds=round(cpu,2),
                                        first_response_ms=first_ms,ms=final_ms,calls=last-before)
                            samples.append(sample)
                            with path.open("a") as f:f.write(json.dumps(sample)+"\n")
                            if turns==1 or turns%10==0:print(sample,flush=True)
                            if time.monotonic()>=deadline:break
                            time.sleep(max(0,min(t+interval,deadline)-time.monotonic()))
                    finally:
                        if p.poll() is None:
                            p.send_signal(signal.SIGINT)
                            try:p.wait(timeout=12)
                            except subprocess.TimeoutExpired:
                                p.kill()
                                p.wait()
                                raise
                        p.stdin.close()
                        keep={"ev","t","why","id","result","ms","action","to","screen","images","usd",
                              "calls","drifted","from","plain","execute","type"}
                        with (report/"events.jsonl").open("a") as retained:
                            for f in sorted((home/"isolated-logs").glob("run-*.jsonl")):
                                assert TOKEN.encode() not in f.read_bytes()
                                for raw in f.read_text().splitlines():
                                    if raw.strip():
                                        entry={k:v for k,v in json.loads(raw).items() if k in keep}
                                        retained.write(json.dumps(dict(launch=rnd+1,**entry),ensure_ascii=False)+"\n")
                    assert p.returncode==0,p.returncode
                    usage.append(samples[-1]["cpu_seconds"])
                files=list((home/"isolated-logs").glob("*.jsonl"))
                assert files and all(TOKEN.encode() not in f.read_bytes() for f in files)
                assert not list(home.glob("*.dat"))
        server.shutdown()
        with server.cv:
            server.cv.wait_for(lambda:len(server.answered)+len(server.abandoned)==server.requests,timeout=3)
        refreshed=audit_events(report/"events.jsonl",rounds,samples,alternate)
        extra=server.requests-2*len(samples)
        assert server.requests==sum(s["calls"] for s in samples)
        assert len(server.abandoned)<=extra<=refreshed
        if require_refresh:assert refreshed>0,"Refresh was never triggered"
        assert server.images>=len(samples), "missing screenshots"
        output=log.read_text()
        assert TOKEN not in output
        assert output.count("✓ 完成")==len(samples), "one completed task for every turn"
        assert output.count("→ 点击")==len(samples), "one controlled click per task"
        result=dict(binary_sha256=digest,starts=rounds,elapsed=round(time.monotonic()-start,1),
                    requests=server.requests,images=server.images,turns=len(samples),
                    rss_peak_mib=max(s["rss_mib"] for s in samples),rss_first_mib=samples[0]["rss_mib"],
                    rss_last_mib=samples[-1]["rss_mib"],cpu_peak_pct=max(s["cpu_pct"] for s in samples),
                    cpu_avg_pct=round(sum(s["cpu_pct"] for s in samples)/len(samples),2))
        def nearest(field,p):
            return sorted(s[field] for s in samples)[math.ceil(len(samples)*p)-1]
        segment=min(20,max(1,len(samples)//4))
        result.update(local_only=True,paid_requests=0,exit_ok=rounds,completed=output.count("✓ 完成"),
                      confirmed_clicks=len(samples),extra_screen_requests=extra,
                      stale_frame_cancellations=refreshed,discarded_before_peer=refreshed-extra,
                      alternating=alternate,forced_reply_delay_ms=delay_ms,input_to_final_response_ms=dict(p50=nearest("ms",.50),p95=nearest("ms",.95),
                                                       maximum=max(s["ms"] for s in samples)),
                      rss_median_mib=statistics.median(s["rss_mib"] for s in samples),
                      rss_segment_size=segment,
                      rss_first_segment_median_mib=statistics.median(s["rss_mib"] for s in samples[:segment]),
                      rss_last_segment_median_mib=statistics.median(s["rss_mib"] for s in samples[-segment:]),
                      cpu_p95_pct=nearest("cpu_pct",.95),
                      cpu_seconds_sampled=round(sum(usage),2),
                      input_to_first_response_ms=dict(p50=nearest("first_response_ms",.50),
                                                      p95=nearest("first_response_ms",.95)),
                      interval_seconds=interval, turns_slower_than_interval=sum(
                          s["ms"]>1000*interval for s in samples))
        assert len(server.answered) + len(server.abandoned) == server.requests
        assert all(s["ms"] >= s["first_response_ms"] >= 0 for s in samples)
        if len(samples) >= 4:
            result["quarters"]=[]
            for i in range(4):
                window=samples[i*len(samples)//4:(i+1)*len(samples)//4]
                result["quarters"].append(dict(
                    samples=len(window),
                    median_rss_mib=round(statistics.median(x["rss_mib"] for x in window),3),
                    median_ms=statistics.median(x["ms"] for x in window),
                    p95_ms=sorted(x["ms"] for x in window)[math.ceil(len(window)*.95)-1]))
        assert hashlib.sha256(exe.read_bytes()).hexdigest()==digest,"Binary changed during run"
        (report/"result.json").write_text(json.dumps(result,indent=2)+"\n")
        print("PASSED",result)

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("--binary",type=Path,default=ROOT/"target/release/sayhand")
    parser.add_argument("--seconds",type=int,default=0)
    parser.add_argument("--interval",type=int,default=30)
    parser.add_argument("--rounds",type=int,default=1)
    parser.add_argument("--sim",type=Path,default=ROOT/"testdata/sim/sim.json")
    parser.add_argument("--out",type=Path,default=ROOT/".build"/("offline-"+str(int(time.time()))))
    parser.add_argument("--delay-second-ms",type=int,default=0)
    parser.add_argument("--require-refresh",action="store_true")
    parser.add_argument("--alternate-windows",action="store_true")
    opt=parser.parse_args()
    if not 0<=opt.delay_second_ms<=2000 or opt.seconds<0 or opt.interval<1 or opt.rounds<1:parser.error("invalid duration or repetition count")
    run(opt.binary,opt.seconds,opt.interval,opt.out.resolve(),opt.sim,opt.rounds,opt.delay_second_ms,opt.require_refresh,opt.alternate_windows)
