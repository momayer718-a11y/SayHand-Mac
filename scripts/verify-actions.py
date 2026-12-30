#!/usr/bin/env python3
"""Bind the Mac action table to one full, passing Rust test run."""
import argparse
import hashlib
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]

def tested(log):
    counts = re.findall(r"^test result: ok\. (\d+) passed; 0 failed; (\d+) ignored;", log, re.M)
    if not counts or "test result: FAILED" in log or "panicked at" in log:
        raise ValueError("Incomplete or failed tests")
    return sum(int(x) for x, _ in counts), sum(int(x) for _, x in counts)

def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("directory",type=Path)
    d = ap.parse_args().directory.resolve()
    table = (ROOT/"docs/macOS-actions.md").read_text()
    source = (ROOT/"src/action.rs").read_text()
    enum = source.split("pub enum Action {",1)[1].split("\n}",1)[0]
    names = re.findall(r"^    ([A-Z]\w+)(?: |,)",enum,re.M)
    pairs = re.findall(r"^\| (\w+) \| [^|]+ \| `(\w+)` \|$",table,re.M)
    assert len(names) == 31 and names == [name for name,_ in pairs]
    found = (d/"discovered.txt").read_text()
    tests = [line[:-6] for line in found.splitlines() if line.endswith(": test")]
    def unique(suffix):
        hits = [f for f in tests if f.endswith("::"+suffix)]
        if len(hits) != 1: raise ValueError((suffix,hits))
        return hits[0]
    normal = {name:unique(func) for name,func in pairs}
    extra = [unique(s) for s in re.findall(r"^\* `(\w+)`",table,re.M)]
    assert len(extra) >= 5
    a = (d/"tests.log").read_text(errors="replace")
    b = (d/"ignored.log").read_text(errors="replace")
    passed, excluded = tested(a)
    explicit, rest = tested(b)
    assert passed + excluded == len(tests) and excluded == explicit and rest == 0
    assert all("test "+case+" ... " in a or "test "+case+" ... " in b for case in normal.values())
    digest = (d/"test-program.sha256").read_text().split()[0]
    assert re.fullmatch("[0-9a-f]{64}",digest)
    record = dict(test_program=digest, discovered=len(tests), passed=passed, extra_passed=explicit,
                  table_sha256=hashlib.sha256(table.encode()).hexdigest(), positive=normal,
                  cancellation_and_safety=extra)
    (d/"actions.json").write_text(json.dumps(record,indent=2)+"\n")
    print("ACTION_MATRIX_OK",len(normal),"actions",len(tests),"tests")

if __name__ == "__main__":
    main()
