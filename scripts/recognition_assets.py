#!/usr/bin/env python3
"""Optional on-device ASR test dependency. No pip installation or persistent service.

Only a deliberate --download fetches the two named public artifacts. The test
runner opens a fresh private copy of the SHA-256 checked archives. No DLL, model
or voice data becomes a dependency or resource of the distributed application.
"""
import argparse
from contextlib import contextmanager
import ctypes as c
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import urllib.request
import wave
import zipfile

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT/".build"/"local-asr"
MODEL = "vosk-model-small-cn-0.22"
FILES = {
    "vosk.whl": (
        "https://files.pythonhosted.org/packages/44/19/5e8299237bc2005c3d155d3b48adba6fd6484465ad5c970302fc1d37947d/vosk-0.3.44-py3-none-macosx_10_6_universal2.whl",
        4710953, "029d0b3d6a5cff874c575b8a5814a4cccfb37608cff52e846c02a8c67a882801"),
    "model.zip": (
        "https://alphacephei.com/vosk/models/vosk-model-small-cn-0.22.zip",
        43898754, "3af8b0e7e0f835ae9d414ce5df580237a3cfb08d586c9fbbb0f7ff29ad5b14ba"),
}

def verified(name,download=False):
    url,size,sha=FILES[name]
    path=CACHE/name
    if path.is_symlink():raise ValueError("Refusing symbolic link")
    if not path.exists() and download:
        CACHE.mkdir(exist_ok=True,parents=True)
        with urllib.request.urlopen(url,timeout=120) as conn:
            if not conn.geturl().startswith("https://"):raise ValueError("HTTPS required")
            data=conn.read(size+1)
        if len(data)!=size or hashlib.sha256(data).hexdigest()!=sha:
            raise ValueError(f"Download mismatch: {name}")
        with path.open("xb") as f:f.write(data)
    if not path.is_file() or path.stat().st_size!=size:
        raise FileNotFoundError(f"Missing {name}, see scripts/recognition_assets.py --download")
    with path.open("rb") as f:
        if hashlib.file_digest(f,"sha256").hexdigest()!=sha:raise ValueError(f"Wrong digest: {name}")
    return path

def extract(base):
    with zipfile.ZipFile(verified("vosk.whl")) as wheel:
        lib=base/"libvosk.dyld"
        with wheel.open("vosk/libvosk.dyld") as binary,lib.open("xb") as f:
            shutil.copyfileobj(binary,f)
    with zipfile.ZipFile(verified("model.zip")) as model:
        for item in model.infolist():
            if not item.filename.startswith(MODEL+"/") or ".." in Path(item.filename).parts:
                raise ValueError("Unexpected entry in the model")
            model.extract(item,base)
    return lib,base/MODEL

class Recognizer:
    """Use the native universal2 wheel's public C ABI, without Python wrapper dependencies."""
    def __init__(self,base):
        dll,folder=extract(base)
        self.lib=c.CDLL(str(dll))
        def fn(name,out,*args):
            f=getattr(self.lib,"vosk_"+name)
            f.restype=out
            f.argtypes=args
            return f
        P,S,I=c.c_void_p,c.c_char_p,c.c_int
        fn("set_log_level",None,I)(-1)
        self.model=fn("model_new",P,S)(os.fsencode(folder))
        if not self.model:raise RuntimeError("Could not load offline ASR model")
        self.release=fn("model_free",None,P)
        self.new=fn("recognizer_new",P,P,c.c_float)
        self.free=fn("recognizer_free",None,P)
        self.accept=fn("recognizer_accept_waveform",I,P,S,I)
        self.partial=fn("recognizer_partial_result",S,P)
        self.final=fn("recognizer_final_result",S,P)
    def close(self):
        if self.model:
            self.release(self.model)
            self.model=None
    @contextmanager
    def stream(self):
        """Feed the received 24 kHz packets, without a recognition grammar."""
        if not self.model:raise RuntimeError("Offline ASR model is closed")
        handle=self.new(self.model,24000)
        if not handle:raise RuntimeError("Could not initialize offline ASR")
        def append(pcm, preview=False):
            if not pcm or len(pcm)%2:raise ValueError("Expected complete PCM16 samples")
            if self.accept(handle,pcm,len(pcm))<0:raise RuntimeError("ASR decode failed")
            if preview:
                return "".join(json.loads(self.partial(handle)).get("partial","").split())
        def finish():
            text=json.loads(self.final(handle))["text"]
            return "".join(text.split())
        try:yield append,finish
        finally:self.free(handle)
    def decode(self,wav):
        with wave.open(io.BytesIO(wav)) as source:
            rate=source.getframerate()
            if (rate,source.getnchannels(),source.getsampwidth())!=(24000,1,2):
                raise ValueError("Expected mono PCM16 at 24 kHz")
            pcm=source.readframes(source.getnframes())
        with self.stream() as (append,finish):
            append(pcm)
            return finish(),round(len(pcm)*500/rate)

if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--download",action="store_true",help="fetch required public archives if absent")
    a=ap.parse_args()
    os.umask(0o077)
    for name in FILES:
        print(verified(name,a.download).name,"SHA-256 OK")
