#!/usr/bin/env python3
"""Send a generated board and synthetic voice through the shipping WebRTC code.

The second WebRTC implementation uses no ICE servers. Signaling is restricted
to 127.0.0.1, both SDP documents contain only this host's candidates. Neither
SDP nor network addresses nor audio content are recorded in the report.
"""
import argparse
import asyncio
import base64
from contextlib import suppress
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import signal
import struct
import subprocess
import tempfile
import threading
import time
import wave
import zlib

import aiortc
from aiortc import RTCConfiguration, RTCPeerConnection, RTCSessionDescription
from aiortc.mediastreams import MediaStreamError
from aiohttp import web
import av
import ifaddr

from offline_run import ROOT,TOKEN
from practice_suite import settings
from recognition_assets import Recognizer,MODEL
from recognition_board import LocalPeer,prepare,choose
from recognition_stream import TEST_AUDIO

CANDIDATE=ROOT/"dist"/"sayhand"

def host_sdp(data):
    """Use addresses assigned to this Mac and routed over its loopback.

    Private ranges can belong to a VPN. A local Wi-Fi address can be in a
    shared range. Decide by the actual route, never by address class alone.
    """
    addresses=set()
    for adapter in ifaddr.get_adapters():
        for ip in adapter.ips:
            if not ip.is_IPv4:continue
            route=subprocess.run(["/sbin/route","-n","get",ip.ip],text=True,capture_output=True,timeout=3)
            if route.returncode==0 and re.search(r"^\s*interface:\s+lo0\s*$",route.stdout,re.M):
                addresses.add(ip.ip)
    output=[]
    candidates=0
    for line in data.splitlines():
        if line.startswith("a=candidate:"):
            fields=line.split()
            if not (len(fields)>=8 and fields[6:8]==["typ","host"] and fields[4] in addresses):
                continue
            candidates+=1
        output.append(line)
    if candidates==0:raise RuntimeError("No usable host-only ICE candidate")
    return "\r\n".join(output)+"\r\n"

def gray_png(frame):
    """Convert decoded H.264 luminance to a lossless image for independent OCR."""
    w,h=frame.width,frame.height
    assert w<=1920 and h<=1080
    plane=frame.reformat(format="gray").planes[0]
    raw=bytes(plane)
    def chunk(name,data):
        return struct.pack(">I",len(data))+name+data+struct.pack(">I",zlib.crc32(name+data))
    body=b"".join(b"\0"+raw[i*plane.line_size:i*plane.line_size+w] for i in range(h))
    header=struct.pack(">IIBBBBB",w,h,8,0,0,0,0)
    return (b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",header)
            +chunk(b"IDAT",zlib.compress(body,2))+chunk(b"IEND",b""))

def inspect_image(vision,image):
    raw=subprocess.run([vision,"scan"],input=image,capture_output=True,check=True,timeout=50).stdout
    return json.loads(raw)

class Remote:
    def __init__(self,server):
        self.server=server
        self.pc=None
        self.work=[]
        self.channel=None
        self.audio_ms=self.bytes=0
        self.frame=None
        self.last_active=0
        self.said=False
        self.ends=0
        self.offers=self.sockets=self.pictures=0
        self.audio_packets=0
        self.channel_ready=0
        self.kinds=[]
        self.errors=[]
        self.conn=[]
        self.received=set()
        self.refused=server.mode=="rejected"

    def authorized(self,req):
        return req.headers.get("Authorization")=="Bearer "+TEST_AUDIO and req.remote=="127.0.0.1"

    async def offer(self,req):
        if not self.authorized(req):raise web.HTTPForbidden()
        self.offers+=1
        if self.offers!=1:raise web.HTTPConflict()
        try:
            body=await req.json()
            transport,session=body["transport"],body["session"]
            assert session["store"] is False and session["model"]=="gpt-live-1.2"
            assert session["delegation"]["type"]=="decisions" and "audio" not in session
            assert transport["type"]=="webrtc"
            offer=host_sdp(transport["sdp"])
            assert "opus/48000" in offer.lower() and "h264/90000" in offer.lower()
            if self.refused:return web.json_response(dict(error="synthetic refusal"),status=503)
            pc=self.pc=RTCPeerConnection(RTCConfiguration(iceServers=[]))

            @pc.on("connectionstatechange")
            def status():
                self.conn.append(pc.connectionState)

            @pc.on("datachannel")
            def channel(c):
                if c.label!="oai-events" or self.channel is not None:
                    self.errors.append("unexpected event channel")
                    return
                self.channel=c
                def start():
                    self.channel_ready+=1
                    self.emit("session.started")
                if c.readyState=="open":start()
                else:c.on("open",start)
                @c.on("message")
                def message(msg):
                    e=json.loads(msg)
                    self.kinds.append(e["type"])
                    if e["type"]=="session.close":
                        self.ends+=1
                        self.emit("session.closed",usage=dict(seconds=self.audio_ms/1000))

            @pc.on("track")
            def track(t):
                self.received.add(t.kind)
                self.work.append(asyncio.create_task(self.consume(t)))

            await pc.setRemoteDescription(RTCSessionDescription(sdp=offer,type="offer"))
            await pc.setLocalDescription(await pc.createAnswer())
            answer=host_sdp(pc.localDescription.sdp)
            assert "h264/90000" in answer.lower() and "opus/48000" in answer.lower()
            return web.json_response(dict(transport=dict(type="webrtc",sdp=answer)))
        except Exception as exc:
            self.errors.append("offer "+type(exc).__name__)
            return web.json_response(dict(error="bad offer"),status=400)

    def emit(self,kind,**payload):
        self.channel.send(json.dumps(dict(type=kind,**payload)))

    def packets(self,data,append,finish):
        if self.said:return []
        self.audio_packets+=1
        assert data and len(data)%2==0
        self.bytes+=len(data)
        self.audio_ms=round(self.bytes/48)
        append(data)
        if any(6<=v<250 for v in data[1::2]):self.last_active=self.audio_ms
        if not self.last_active or self.audio_ms-self.last_active<600:return []
        self.said=True
        text=finish()
        self.server.clips.append(dict(text=text,audio_ms=self.audio_ms,packets=self.audio_packets))
        item="local-command"
        answers=[dict(name=k,probability=1.0) for k in ("addressed","actionable")]
        return [dict(type="session.input_transcript.delta",event_id=item,delta=text,end_ms=self.last_active),
                dict(type="decision.event",source_event_id=item,event=dict(decision=dict(answers=answers)))]

    async def consume(self,track):
        try:
            if track.kind=="video":
                while True:
                    frame=await track.recv()
                    self.pictures+=1
                    if self.frame is None:
                        self.frame=gray_png(frame)
            else:
                assert track.kind=="audio"
                resampler=av.AudioResampler(format="s16",layout="mono",rate=24000)
                with self.server.decoder.stream() as (append,finish):
                    while True:
                        frame=await track.recv()
                        if self.said:continue
                        for f in resampler.resample(frame):
                            data=bytes(f.planes[0])[:f.samples*2]
                            for msg in self.packets(data,append,finish):
                                self.channel.send(json.dumps(msg))
        except MediaStreamError:
            return
        except Exception as exc:
            self.errors.append(track.kind+" "+type(exc).__name__)

    async def fallback(self,req):
        if not self.refused or not self.authorized(req):raise web.HTTPForbidden()
        self.sockets+=1
        ws=web.WebSocketResponse(compress=False)
        await ws.prepare(req)
        try:
            hello=await ws.receive_json(timeout=10)
            session=hello["session"]
            assert self.offers==1 and hello["type"]=="session.start"
            assert session["store"] is False and session["model"]=="gpt-live-1.2"
            assert session["audio"]["format"]==dict(type="audio/pcm",rate=24000)
            await ws.send_json(dict(type="session.started"))
            with self.server.decoder.stream() as (append,finish):
                async for message in ws:
                    e=message.json()
                    if e["type"]=="session.close":
                        self.ends+=1
                        await ws.send_json(dict(type="session.closed",usage=dict(seconds=self.audio_ms/1000)))
                        break
                    if e["type"]=="session.input_audio.append":
                        data=base64.b64decode(e["audio"],validate=True)
                        assert len(data)==1920
                        for part in self.packets(data,append,finish):
                            await ws.send_json(part)
                    else:
                        assert "image" not in json.dumps(e) and "video" not in json.dumps(e)
                        self.kinds.append(e["type"])
        except Exception as exc:
            self.errors.append("fallback "+type(exc).__name__)
        return ws

    async def close(self):
        if self.pc:await self.pc.close()
        for task in self.work:task.cancel()
        if self.work:await asyncio.gather(*self.work,return_exceptions=True)

def pad_sound(home):
    with wave.open(str(home/"sample.wav")) as f:
        assert (f.getframerate(),f.getnchannels(),f.getsampwidth())==(24000,1,2)
        speech=f.readframes(f.getnframes())
    with wave.open(str(home/"input.wav"),"wb") as f:
        f.setparams((1,2,24000,0,"NONE","not compressed"))
        f.writeframes(bytes(24000)+speech+bytes(48000*5))

async def trial(dest,vision,decoder,mode,case):
    name=f"{mode}-{case:02d}"
    with tempfile.TemporaryDirectory(dir=dest) as tmp, \
         http.server.ThreadingHTTPServer(("127.0.0.1",0),LocalPeer) as server:
        home=Path(tmp)
        command,kind,expected,labels=prepare(home,vision,case,mode)
        pad_sound(home)
        server.mode,server.vision,server.decoder=mode,vision,decoder
        server.errors,server.clips,server.decisions=[],[],[]
        server.actions=server.disconnects=0
        server.completed,server.lock=threading.Event(),threading.Lock()
        remote=Remote(server)
        app=web.Application(client_max_size=1500000)
        app.router.add_post("/v1/live/sessions",remote.offer)
        app.router.add_get("/v1/live/sessions",remote.fallback)
        runner=web.AppRunner(app,access_log=None,shutdown_timeout=3)
        await runner.setup()
        site=web.TCPSite(runner,"127.0.0.1",0)
        await site.start()
        url=f"http://127.0.0.1:{runner.addresses[0][1]}/v1"
        cfg=home/"settings.toml"
        base=settings("openai",server.server_port,"gpt-live-1.2").replace("hedge_ms=15000","hedge_ms=0")
        cfg.write_text(base+f'''
[live]
url="{url}"
key_env="SAYHAND_TEST_AUDIO"
open_apps=false
watch=true
''')
        env=dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin",LANG="en_US.UTF-8",HOME=tmp,TMPDIR=tmp,
                 SAYHAND_HOME=tmp,SAYHAND_FAKE_TOKEN=TOKEN,SAYHAND_AUDIO_FILES_ONLY="1",SAYHAND_TEST_AUDIO=TEST_AUDIO)
        worker=threading.Thread(target=server.serve_forever,args=(.05,),daemon=True)
        worker.start()
        log=dest/(name+".log")
        start=time.monotonic()
        try:
            with log.open("wb") as out:
                proc=await asyncio.create_subprocess_exec(CANDIDATE,"run","--config",cfg,"--sim",home/"sim.json",
                    "--once","32","--wav",home/"input.wav",cwd=home,env=env,stdin=subprocess.DEVNULL,stdout=out,stderr=out)
                try:
                    await asyncio.wait_for(proc.wait(),timeout=44)
                finally:
                    if proc.returncode is None:
                        proc.send_signal(signal.SIGINT)
                        with suppress(asyncio.TimeoutError):await asyncio.wait_for(proc.wait(),8)
                        if proc.returncode is None:proc.kill();await proc.wait()
        finally:
            await remote.close()
            await runner.cleanup()
            server.shutdown()
            worker.join(timeout=5)
            with server.lock:pass
        elapsed=round(time.monotonic()-start,3)
        events=[json.loads(x) for log_file in sorted((home/"logs-test").glob("run-*.jsonl"))
                for x in log_file.read_text().splitlines() if x.strip()]
        assert all(t not in log.read_text(errors="replace") and t not in str(events) for t in (TOKEN,TEST_AUDIO))
        moves=[e.get("to") for e in events if e["ev"]=="sim"]
        calls=[e["action"].split("(")[0] for e in events if e["ev"]=="call"]
        sessions=[e["sees"] for e in events if e["ev"]=="ears_up"]
        blind=sum(e["ev"]=="blind" for e in events)
        decoded=inspect_image(vision,remote.frame) if remote.frame else None
        clip=server.clips[0]["text"] if server.clips else ""
        video_ocr=choose(clip,decoded)[0] if decoded else None
        wants_video=not remote.refused
        media_ok=(remote.sockets==0 and remote.channel_ready==1 and "connected" in remote.conn and
                  remote.received=={"audio","video"} and remote.pictures>=2 and video_ocr==kind and
                  sorted("".join(x["text"].split()) for x in decoded["labels"])==sorted(s+"车站" for s in labels)
                  if wants_video else remote.sockets==1 and remote.channel_ready==remote.pictures==0 and not remote.received)
        errors=server.errors+remote.errors
        ok=(media_ok and not errors and proc.returncode==0 and remote.ends==remote.offers==1 and sessions==[wants_video]
            and blind==int(remote.refused) and server.completed.is_set() and moves==expected and clip==command
            and len(server.clips)==len(server.decisions)==1 and server.decisions[0]["verdict"]==kind
            and calls==(["click","done"] if kind=="unique" else ["done"])
            and all(sum(e["ev"]==key for e in events)==1 for key in ("heard","decision","exit"))
            and events[0]["ev"]=="start" and events[0]["execute"] is False)
        result=dict(mode=mode,case=case,ok=ok,seconds=elapsed,errors=errors,exit=proc.returncode,expected=command,
                    kind=kind,clips=server.clips,video_ocr=video_ocr,layout=labels,decisions=server.decisions,
                    moves=moves,wanted=expected,calls=calls,sessions=sessions,blind=blind,offers=remote.offers,
                    media=sorted(remote.received),pictures=remote.pictures,sockets=remote.sockets,states=remote.conn,
                    data_ready=remote.channel_ready,closed=remote.ends)
        (dest/(name+".json")).write_text(json.dumps(dict(result,decoded=decoded,events=events),ensure_ascii=False,indent=2))
        print(name,"OK" if ok else "FAILED",remote.offers,remote.sockets,remote.pictures,remote.ends,clip,video_ocr,
              moves,calls,remote.conn,errors,flush=True)
        return result

async def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=Path,required=True)
    p.add_argument("--cases",nargs="+",type=int,choices=range(1,12),default=[1,5,10,11])
    p.add_argument("--modes",nargs="+",choices=["rtc","rejected"],default=["rtc","rejected"])
    args=p.parse_args()
    if not __debug__:raise RuntimeError("Assertions required")
    os.umask(0o077)
    os.environ["VECLIB_MAXIMUM_THREADS"]="1"
    dest=args.out.resolve()
    dest.mkdir(parents=True,exist_ok=False)
    digest=hashlib.sha256(CANDIDATE.read_bytes()).hexdigest()
    with tempfile.TemporaryDirectory(dir=dest) as d:
        root=Path(d)
        helper=root/"vision"
        subprocess.run(["xcrun","clang","-O1","-Wall","-Wextra","-fobjc-arc","-mmacosx-version-min=14.0",
                        "-framework","AppKit","-framework","Vision",ROOT/"scripts/vision-text.m","-o",helper],check=True)
        decoder=Recognizer(root)
        try:
            with decoder.stream() as (append,finish):
                append(bytes(48000))
                assert not finish()
            rows=[await trial(dest,helper,decoder,m,c) for m in args.modes for c in args.cases]
        finally:decoder.close()
    assert hashlib.sha256(CANDIDATE.read_bytes()).hexdigest()==digest
    result=dict(sha256=digest,local_only=True,synthetic=True,paid_requests=0,aiortc=aiortc.__version__,
                av=av.__version__,asr=MODEL,ocr="Apple Vision",passed=sum(r["ok"] for r in rows),
                failed=[(r["mode"],r["case"]) for r in rows if not r["ok"]],cases=rows)
    (dest/"summary.json").write_text(json.dumps(result,ensure_ascii=False,indent=2))
    if result["failed"]:raise SystemExit(1)

if __name__=="__main__":asyncio.run(main())
