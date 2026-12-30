"""Replay the five upstream fixtures and local WAV input via the packaged CLI.

All providers below are fixed loopback fakes. Validate transitions against the
simulator log, independently of the completion the mock service sends.
"""
import base64, struct
import argparse, hashlib, http.server, json, os, signal, subprocess, tempfile, threading, time
from pathlib import Path
from offline_run import stream, ROOT, TOKEN

COMMAND = "在模拟窗口点击测试目标"
CASES = ["sim","answer","dual","keypad","watch","openai-wav","deepseek-wav","deepseek-vad","compatible","missing-tools"]
def act(what,**kw):
    return ("act",{"steps":[dict(do=what,**kw)]})

def plan(case):
    if case=="dual":
        return [("switch_display",{"screen":2})]
    if case=="keypad":
        return [act("click",x=1200,y=435,small=False,target="键盘")]
    if case=="answer":
        return [act("scroll",x=550,y=420,direction="down",notches=4)]
    if case=="watch":
        return [act("watch",x=380,y=180,to_x=1580,to_y=890),("wait",{"for":"screen"})]
    return [act("click",x=998,y=1054,small=False,target="模拟浏览器")]

class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self,*_):pass
    def send_body(self,data,status=200,content="application/json"):
        self.send_response(status)
        self.send_header("Content-Type",content)
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        self.wfile.write(data)
    def do_GET(self):
        self.send_body(b'{"data":[]}')
    def do_POST(self):
        s=self.server
        assert self.headers.get("Authorization")=="Bearer "+TOKEN
        length=int(self.headers.get("Content-Length",0))
        assert 0<length<40000000
        raw=self.rfile.read(length)
        if self.path in ("/v1/audio/transcriptions","/v1/tools/asr"):
            assert b"RIFF" in raw and b"WAVE" in raw and b"audio/wav" in raw
            assert b"gpt-transcribe" in raw or self.path.endswith("/v1/tools/asr")
            s.recordings.append(len(raw))
            return self.send_body(json.dumps(dict(text=COMMAND,duration_ms=1100)).encode())
        assert self.path==("/responses" if s.case.startswith("deepseek-") else "/v1/responses"),self.path
        payload=json.loads(raw)
        if s.case=="deepseek-vad" and not payload.get("stream"):
            assert isinstance(payload["input"],str) and not payload.get("tools")
            value="是" if payload.get("top_logprobs") else "能"
            report={"output":[{"type":"message","content":[{"type":"output_text","text":value}]}],
                    "usage":{"input_tokens":2,"output_tokens":1}}
            return self.send_body(json.dumps(report).encode())
        assert payload.get("stream") and payload.get("tools")
        frames=[c["image_url"] for p in payload["input"] if isinstance(p.get("content"),list)
                for c in p["content"] if c.get("type")=="input_image"]
        s.images.append(len(frames))
        if COMMAND in json.dumps(payload["input"],ensure_ascii=False):s.heard=True
        if s.case=="missing-tools":
            s.finish.set()
            return self.send_body(b'{"error":{"message":"unsupported function tools"}}',400)
        n=len(s.images)
        name,args=s.steps[n-1] if n<=len(s.steps) else ("done",{})
        if n==1:s.first=frames[-1]
        if s.case=="watch" and n>1 and frames[-1]==s.first:
            name,args="wait",{"for":"screen"}
        if s.case.startswith("deepseek-") and n==1:
            frame=base64.b64decode(frames[-1].split(",")[1])
            offset=frame.index(bytes.fromhex("ff c0"))
            h,w=struct.unpack_from(">HH",frame,offset+5)
            args["steps"][0].update(x=round(998*w/1920),y=round(1054*h/1080))
        self.send_body(stream(n,name,args),content="text/event-stream")
        if name=="done":s.finish.set()

def run(case,exe,root,wav):
    provider="deepseek" if case.startswith("deepseek-") else "local" if case in ("compatible","missing-tools") else "openai"
    sim=case if case in CASES[:5] else "sim"
    with tempfile.TemporaryDirectory(dir=root) as temp, http.server.ThreadingHTTPServer(("127.0.0.1",0),Fixture) as server:
        server.case=case
        server.steps=plan(case)
        server.images=[]
        server.heard=False
        server.recordings=[]
        server.finish=threading.Event()
        threading.Thread(target=lambda:server.serve_forever(0.04),daemon=True).start()
        live="deepseek" if case=="deepseek-vad" else ""
        kind="openai" if provider=="local" else provider
        home=Path(temp).resolve()
        settings=home/"settings.toml"
        settings.write_text(f"""[app]
proxy="none"
[model]
provider="{provider}"
session=false
quick=false
hedge_ms=15000
[provider.{provider}]
api="{kind}"
url="http://127.0.0.1:{server.server_port}{'' if provider=='deepseek' else '/v1'}"
key_env="SAYHAND_FAKE_TOKEN"
live="{live}"
small_height=0
twice=false
second_look=false
ahead=false
plain_after_ms=0
[transcribe.{kind}]
streaming_model=""
[session]
away_s=0
[budget]
total_usd=10.0
[log]
text=false
dir="test-logs"
""")
        env={"HOME":str(home),"SAYHAND_HOME":str(home),"SAYHAND_FAKE_TOKEN":TOKEN,"SAYHAND_AUDIO_FILES_ONLY":"1",
             "TMPDIR":str(home),"PATH":"/usr/bin:/bin:/usr/sbin:/sbin","LANG":"en_US.UTF-8"}
        cmd=[str(exe),"run","--config",str(settings),"--sim",str(ROOT/"testdata"/"sim"/(sim+".json")),"--once","30"]
        if case=="watch":cmd=cmd[:-2] # this fixture deliberately waits through several idle intervals
        if case.endswith(("-wav","-vad")):cmd+=["--wav",str(wav)]
        else:cmd+=["--say",COMMAND]
        path=root/(case+".log")
        start=time.monotonic()
        with path.open("wb") as out:
            proc=subprocess.Popen(cmd,cwd=ROOT,env=env,stdin=subprocess.DEVNULL,stdout=out,stderr=out)
            try:
                while proc.poll() is None and not server.finish.wait(0.05) and time.monotonic()-start<50:pass
                if proc.poll() is None:
                    time.sleep(.65)
                    proc.send_signal(signal.SIGINT)
                proc.wait(timeout=6)
            finally:
                if proc.poll() is None:
                    proc.kill();proc.wait()
                server.shutdown()
        events=[]
        for file in (home/"test-logs").glob("run-*.jsonl"):
            events+=[json.loads(line) for line in file.read_text().splitlines() if line.strip()]
        log=path.read_text()
        assert TOKEN not in log and TOKEN not in str(events)
        changes=[e["to"] for e in events if e["ev"]=="sim" and e.get("to")]
        displays=[e["screen"] for e in events if e["ev"]=="ask"]
        result=dict(scenario=case,provider=provider,images=server.images,audio_bytes=server.recordings,
                    changes=changes,displays=displays,exit=proc.returncode,ms=round(1000*(time.monotonic()-start)))
        (root/(case+".json")).write_text(json.dumps(dict(result,events=events),ensure_ascii=False,indent=2))
        assert proc.returncode==0 and server.finish.is_set() and sum(server.images)>0,(result,log[-360:])
        assert events and all(e.get("execute") is not True for e in events)
        if case=="missing-tools":
            assert not changes and "✓ 完成" not in log and any(e["ev"] in ("ask_failed","failed","failure","trouble","error","answer_error") for e in events),(result,[e['ev'] for e in events])
        else:
            assert "✓ 完成" in log,(result,log[-200:])
            if case=="dual":assert 2 in displays,result
            else:
                target={"answer":"prices_down","keypad":"k1","watch":"inst2"}.get(case,"browser")
                assert target in changes,result
        if case.endswith(("-wav","-vad")):
            assert server.recordings and server.heard,result
        return result

if __name__=="__main__":
    ap=argparse.ArgumentParser()
    ap.add_argument("--binary",type=Path,default=ROOT/"dist/sayhand")
    ap.add_argument("--out",type=Path,default=ROOT/".build"/("fixture-"+str(int(time.time()))))
    ap.add_argument("--cases",nargs="+",choices=CASES,default=CASES)
    args=ap.parse_args()
    exe=args.binary.resolve()
    root=args.out.resolve()
    root.mkdir(parents=True,exist_ok=False)
    wav=root/"test.wav"
    if any(c.endswith(("-wav","-vad")) for c in args.cases):
        subprocess.run(["/usr/bin/say","-v","Tingting","-r","190","-o",str(wav),"--file-format=WAVE","--data-format=LEI16@24000",COMMAND+"。"],check=True,timeout=15)
    results=[]
    failed=[]
    for name in args.cases:
        try:
            item=run(name,exe,root,wav)
            print("PASS",item,flush=True)
            results.append(item)
        except Exception as e:
            print("FAIL",name,repr(e),flush=True)
            failed.append(name)
    summary=dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),passed=results,failed=failed)
    (root/"summary.json").write_text(json.dumps(summary,indent=2))
    if failed:raise SystemExit(1)
