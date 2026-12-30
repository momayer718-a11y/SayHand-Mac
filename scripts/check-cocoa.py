#!/usr/bin/env python3
"""Exercise the Swift encoder without addressing the keyboard, mouse or any other app.

Import only the marked sections of the app source. Use a private event list
and no device-state fallback. The test supplies fake focus,
permission and generation signals. The generated module has no event tap,
global event posting, microphone or screen reader.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from private_encoder import check_imports, encoder

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
os.umask(0o077)
code = Path("scripts/input-probe.swift").read_text() + "\n" + encoder()
if re.search(r'(\.post\b|postToPid|\.tapCreate|CGEventPost|CGWarp|CGAssociate|NSEvent\.add|\.performSelector|SHPostSelf|\.openApplication)',code):
    raise RuntimeError("This test can only consume private events")

def output(*cmd):
    return subprocess.check_output(cmd,text=True).strip()
swift=Path(output("xcrun","-f","swiftc"))
sdk=output("xcrun","--show-sdk-path")
inc=swift.parent.parent/"include/swift"
Path(".build").mkdir(exist_ok=True)
with tempfile.TemporaryDirectory(dir=".build",prefix="event-test-") as tmp:
    base=Path(tmp).resolve()
    unit=base/"Probe.swift"
    unit.write_text(code)
    args=[swift,"-target","arm64-apple-macosx14.0","-sdk",sdk,"-module-cache-path",
          ".build/swift-modules","-swift-version","5","-parse-as-library"]
    module=[inc/"module.modulemap",inc/"bridging.modulemap"]
    if all(p.is_file() and "module SwiftBridging" in p.read_text() for p in module):
        (base/"empty").touch()
        overlay=dict(version=0,roots=[{"type":"file","name":str(module[0]),"external-contents":str(base/"empty")}])
        (base/"overlay").write_text(json.dumps(overlay))
        args.extend(["-vfsoverlay",base/"overlay"])
    exe=base/"probe"
    # A cold SDK module cache can take minutes under memory pressure. Do not
    # tear down the compiler driver while it still owns a frontend process.
    subprocess.run([*args,unit,"-o",exe],check=True)
    check_imports(exe)
    subprocess.run([exe],check=True,timeout=45)
