#!/usr/bin/env python3
"""Use an empty temporary home; never copy the current user's configuration."""
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT=Path(__file__).resolve().parents[1]
def main():
    (ROOT/".build").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="install-test-",dir=ROOT/".build") as tmp:
        root=Path(tmp)
        fs=root/"Library"/"Application Support"
        settings=fs/"SayHand"
        settings.mkdir(parents=True)
        env={"PATH":"/usr/bin:/bin:/usr/sbin:/sbin","HOME":tmp,"TMPDIR":tmp}
        def run(*args,ok=True):
            r=subprocess.run([sys.executable,"-B",str(ROOT/"scripts/install.py"),*args],env=env,cwd=ROOT,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,timeout=45)
            assert (r.returncode==0)==ok,(args,r.stdout,r.stderr)
            return r.stdout.strip()
        digest=hashlib.sha256((ROOT/"dist/sayhand").read_bytes()).hexdigest()
        app=root/"Applications/SayHand.app"
        assert not app.exists()
        run("install")
        assert run("verify")==digest
        cmd=[str(app/"Contents/MacOS/sayhand"),"mac-self-test"]
        subprocess.run(cmd,env=env,check=True,timeout=20)
        file=settings/"settings.toml"
        file.write_text("first")
        opaque=settings/"test.dat"
        opaque.write_text("fake protected item")
        marker=run("install").splitlines()[0].split()[-1]
        assert "bundle settings" in run("list")
        assert not list((fs/"SayHand Updates").rglob("test.dat"))
        file.write_text("second")
        run("rollback",marker)
        assert run("verify")==digest and file.read_text()=="second"
        run("restore-settings",marker)
        assert file.read_text()=="first" and opaque.read_text()=="fake protected item"
        run("rollback","../",ok=False)
        removed=run("remove").splitlines()[0].split()[-1]
        assert not app.exists() and file.exists() and opaque.exists()
        run("rollback",removed)
        assert run("verify")==digest
        run("remove")
        app.mkdir()
        (app/"unrelated").write_text("not ours")
        run("install",ok=False)
        assert (app/"unrelated").read_text()=="not ours"
        print("OK install update rollback restore-settings retire reinstall unrelated-app protection",digest)
if __name__=="__main__":main()
