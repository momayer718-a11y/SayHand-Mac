"""Generated test board, exact-match controller, local speech and image service."""
import base64
import json
import math
import random
import re
import subprocess
import time

from fixture_suite import Fixture
from offline_run import TOKEN, stream
from practice_suite import size_of

CITIES="上海 北京 广州 深圳 南京 武汉 成都 杭州 西安".split()
LAYOUTS=("hold","vad","stream","live","rtc","rejected")

def scan(exe,image):
    blob=base64.b64decode(image.split(",",1)[1],validate=True)
    output=subprocess.run([exe,"scan"],input=blob,capture_output=True,timeout=50,check=True)
    return json.loads(output.stdout)

def choose(utterance,frame):
    """A deliberately narrow test policy: one exact, unique station or abstain."""
    target=re.fullmatch("请点击([一-鿿]{2,4})",utterance)
    if not target:return "unclear",None
    labels=frame["labels"]
    if len(labels)!=9:return "incomplete",None
    titles=["".join(x["text"].split()) for x in labels]
    if not all(re.fullmatch("[一-鿿]{2,4}车站",t) for t in titles):return "incomplete",None
    hits=[row for row,text in zip(labels,titles) if text==target[1]+"车站"]
    if len(hits)>1:return "ambiguous",None
    if len(hits)!=1:return "absent",None
    hit=hits[0]
    if len(set(titles))!=len(titles):return "ambiguous",None
    if not (0<hit["x"]<frame["width"] and 0<hit["y"]<frame["height"]):return "invalid",None
    return "unique",dict(do="click",x=hit["x"],y=hit["y"],small=False,target=hit["text"])

class LocalPeer(Fixture):
    def do_POST(self):
        state=self.server
        if self.headers.get("Authorization")!="Bearer "+TOKEN:return self.send_body(b'{}',403)
        n=int(self.headers.get("Content-Length","0"))
        if not 0<n<12000000:return self.send_body(b'{}',400)
        body=self.rfile.read(n)
        with state.lock:
            try:self.handle_body(body)
            except (BrokenPipeError,ConnectionResetError):
                state.disconnects+=1
            except Exception as exc:
                state.errors.append(type(exc).__name__+": "+str(exc)[:150])
                self.send_body(b'{}',500)
    def handle_body(self,body):
        s=self.server
        if self.path in ("/v1/audio/transcriptions","/v1/tools/asr"):
            assert s.mode in ("hold","vad")
            pos=body.index(b"RIFF")
            end=pos+8+int.from_bytes(body[pos+4:pos+8],"little")
            assert body[pos+8:pos+12]==b"WAVE" and end<=len(body)
            start=time.monotonic()
            phrase,duration=s.decoder.decode(body[pos:end])
            s.clips.append(dict(text=phrase,audio_ms=duration,decode_ms=round((time.monotonic()-start)*1000)))
            return self.send_body(json.dumps(dict(text=phrase,duration_ms=duration)).encode())
        assert self.path in ("/v1/responses","/responses")
        payload=json.loads(body)
        content=payload["input"]
        if not payload.get("stream"):
            # Only the VAD route uses these two routing questions. These
            # classifications remain fixtures, not an intention model test.
            assert s.mode=="vad" and isinstance(content,str) and not payload.get("tools")
            text="是" if payload.get("top_logprobs") else "能"
            out=dict(output=[dict(type="message",content=[dict(type="output_text",text=text)])],
                     usage=dict(input_tokens=2,output_tokens=1))
            return self.send_body(json.dumps(out).encode())
        assert payload.get("tools")
        s.actions+=1
        name,args="done",{}
        if not s.decisions:
            images=[c["image_url"] for p in content if isinstance(p.get("content"),list)
                    for c in p["content"] if c.get("type")=="input_image"]
            image=max(images,key=lambda url:math.prod(size_of(url)))
            # Verify speech actually arrived as text in the visual request.
            text=json.dumps(content,ensure_ascii=False)
            heard=next((x["text"] for x in reversed(s.clips) if x["text"] and x["text"] in text),"")
            assert heard
            start=time.monotonic()
            frame=scan(s.vision,image)
            verdict,click=choose(heard,frame)
            s.decisions.append(dict(heard=heard,ocr=frame,verdict=verdict,click=click,
                                    scan_ms=round((time.monotonic()-start)*1000)))
            if click:name,args="act",dict(steps=[click])
        self.send_body(stream(s.actions,name,args),content="text/event-stream")
        if name=="done":s.completed.set()

def prepare(folder,vision,case,mode):
    kind="unique" if case<=9 else "absent" if case==10 else "ambiguous"
    target=CITIES[case-1] if case<=9 else "厦门" if case==10 else "北京"
    labels=CITIES.copy()
    if kind=="ambiguous":labels[-1]=target
    # Different layouts for repeated instructions. Ground truth stays with
    # the simulator and the scorer and is unavailable to the HTTP handler.
    random.Random(41972+case+100*LAYOUTS.index(mode)).shuffle(labels)
    text="请点击"+target
    with (folder/"frame.png").open("wb") as out:
        job=subprocess.run([vision,"render",*(x+"车站" for x in labels)],stdout=out,stderr=subprocess.PIPE,check=True,timeout=40)
    boxes=json.loads(job.stderr.splitlines()[-1])
    assert len(boxes)==9
    states=dict(board=dict(image="frame.png",on=[]))
    for k,box in enumerate(boxes):
        dest=f"picked_{k}"
        states["board"]["on"].append(dict(do="click",box=box,to=dest,delay_ms=75))
        states[dest]=dict(image="frame.png",on=[])
    (folder/"sim.json").write_text(json.dumps(dict(start="board",states=states)))
    subprocess.run(["/usr/bin/say","-v","Tingting","-r","210","-o",folder/"sample.wav",
                    "--file-format=WAVE","--data-format=LEI16@24000",text],check=True,timeout=40)
    expected=[f"picked_{labels.index(target)}"] if kind=="unique" else []
    return text,kind,expected,labels
