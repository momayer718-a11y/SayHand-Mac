#!/usr/bin/env python3
"""Install, roll back, or retire a verified bundle in the current user's Applications directory.

Never requires administrator privileges. Nothing here uploads, opens a GUI,
changes system permissions, touches Keychain or clears the user's own history.
"""
import argparse
import contextlib
import datetime as dt
import fcntl
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import uuid

ROOT=Path(__file__).resolve().parents[1]
APPS=Path.home()/"Applications"
APP=APPS/"SayHand.app"
DATA=Path.home()/"Library"/"Application Support"/"SayHand"
HISTORY=DATA.parent/"SayHand Updates"
SETTINGS=("settings.toml","prompts","defaults")
EXE=Path("Contents/MacOS/sayhand")

def require(ok,why):
    if not ok: raise SystemExit(why)
def command(*args):
    return subprocess.check_output([str(x) for x in args],text=True).strip()
def digest(app):
    return hashlib.sha256((app/EXE).read_bytes()).hexdigest()
def verify(app):
    require(app.is_dir() and not app.is_symlink(),"Expected an application bundle")
    require((app/EXE).is_file() and not (app/EXE).is_symlink(),"Missing executable")
    require(command("/usr/libexec/PlistBuddy","-c","Print :CFBundleIdentifier",app/"Contents/Info.plist")=="app.sayhand.mac","Unexpected bundle ID")
    command("/usr/bin/codesign","--verify","--deep","--strict",app)
    command("/usr/bin/lipo",app/EXE,"-verify_arch","arm64")
    return digest(app)
def same_origin(target):
    if not os.path.lexists(target):return
    existing=verify(target)
    receipt=HISTORY/"installed.sha256"
    require(receipt.is_file() and receipt.read_text().strip()==existing,"Another copy is installed. Move it aside before continuing.")
    require(subprocess.run(["/usr/sbin/lsof","-t",str(target/EXE)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode==1,"Quit SayHand and try again")
def copy(src,dst):
    require(not os.path.lexists(dst),"Refusing to overwrite an archive")
    require(not src.is_symlink(),"Review symbolic links before making a copy")
    if src.is_dir():shutil.copytree(src,dst,symlinks=True)
    else:shutil.copy2(src,dst,follow_symlinks=False)
def snapshot():
    stamp=dt.datetime.now().strftime("%Y%m%d-%H%M%S")+"-"+uuid.uuid4().hex[:8]
    backup=HISTORY/stamp
    (backup/"config").mkdir(parents=True)
    for item in SETTINGS:
        if (DATA/item).exists():copy(DATA/item,backup/"config"/item)
    print("Snapshot",stamp)
    return backup
def archive(stamp):
    require(re.fullmatch(r"[0-9]{8}-[0-9]{6}-[a-f0-9]{8}",stamp or ""),"Use a snapshot name shown by list")
    path=HISTORY/stamp
    require(path.is_dir() and not path.is_symlink(),"Unknown snapshot")
    return path
def install(source,expected):
    current=verify(source)
    require(expected==current,"SHA-256 mismatch")
    same_origin(APP)
    APPS.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".sayhand-",dir=APPS) as temp:
        staged=Path(temp)/"SayHand.app"
        command("/usr/bin/ditto",source,staged)
        require(verify(staged)==expected,"Staged copy did not match")
        saved=snapshot()
        old=saved/"SayHand.app"
        receipt=HISTORY/"installed.sha256"
        staged_receipt=saved/"new.sha256"
        staged_receipt.write_text(current+"\n")
        if APP.exists():
            (saved/"previous.sha256").write_text(digest(APP)+"\n")
            APP.rename(old)
        try:
            staged.rename(APP)
            require(verify(APP)==expected,"Installed copy did not match")
            staged_receipt.replace(receipt)
        except BaseException:
            if APP.exists() and not staged.exists():APP.rename(staged)
            if old.exists() and not APP.exists():old.rename(APP)
            raise
    print("Installed",APP,current)
def restore_config(src):
    same_origin(APP)
    require((src/"config"/"settings.toml").is_file(),"No settings in this snapshot")
    DATA.mkdir(parents=True,exist_ok=True)
    saved=snapshot()
    originals=saved/"pre-restore"
    originals.mkdir()
    with tempfile.TemporaryDirectory(dir=DATA) as t:
        for name in SETTINGS:
            p=src/"config"/name
            if p.exists():copy(p,Path(t)/name)
        applied=[]
        try:
            for name in SETTINGS:
                staged=Path(t)/name
                if not staged.exists():continue
                if os.path.lexists(DATA/name):(DATA/name).rename(originals/name)
                applied.append(name)
                staged.rename(DATA/name)
        except BaseException:
            for name in reversed(applied):
                if (DATA/name).exists() and not (Path(t)/name).exists():(DATA/name).rename(Path(t)/name)
                if (originals/name).exists():(originals/name).rename(DATA/name)
            raise
    print("Settings restored. Accounts, cost ledger and history unchanged.")
def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("action",nargs="?",default="install",choices=["install","rollback","restore-settings","list","remove","verify"])
    ap.add_argument("snapshot",nargs="?")
    a=ap.parse_args()
    os.umask(0o077)
    if a.action=="verify":
        print(verify(APP))
        return
    if a.action=="list":
        if HISTORY.exists():
            for p in sorted(HISTORY.iterdir(),reverse=True):
                if p.is_dir() and (p/"config").is_dir():
                    print(p.name,"bundle" if (p/"SayHand.app").exists() else "-", "settings" if (p/"config"/"settings.toml").is_file() else "-")
        return
    require(not HISTORY.is_symlink() and not DATA.is_symlink(),"Review linked data directories before updating")
    HISTORY.mkdir(parents=True,exist_ok=True)
    with contextlib.ExitStack() as stack:
        for path in [HISTORY/".lock",DATA/"app.lock"]:
            if not path.parent.exists():continue
            require(not path.is_symlink(),"Unexpected lock link")
            f=stack.enter_context(path.open("ab"))
            try:fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
            except BlockingIOError:raise SystemExit("Quit SayHand or wait for the other installer")
        if a.action=="install":
            entries=(ROOT/"dist/SHA256SUMS").read_text().splitlines()
            expected=next(row.split()[0] for row in entries if row.endswith("SayHand.app/Contents/MacOS/sayhand"))
            install(ROOT/"dist/SayHand.app",expected)
        elif a.action=="rollback":
            src=archive(a.snapshot)
            require((src/"previous.sha256").is_file(),"Snapshot lacks an application")
            install(src/"SayHand.app",(src/"previous.sha256").read_text().strip())
        elif a.action=="restore-settings":
            restore_config(archive(a.snapshot))
        elif a.action=="remove":
            same_origin(APP)
            require(APP.is_dir(),"Already removed")
            dest=snapshot()
            (dest/"previous.sha256").write_text(digest(APP)+"\n")
            APP.rename(dest/"SayHand.app")
            (HISTORY/"installed.sha256").unlink()
            print("Moved the app into the archive. Your files are unchanged.")
if __name__=="__main__":main()
