#!/usr/bin/env python3
"""Compare scheduler delays for a click. Only clocks run. No input device is addressed."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
SOURCE = r'''
mod timing;
use std::time::{Duration, Instant};

fn main() {
    for r in 0..104 {
        for k in 0..2 {
            let current = (r + k) % 2 == 1;
            let start = Instant::now();
            for ms in [18, 16] {
                if current { timing::input_pause(ms) }
                else { std::thread::sleep(Duration::from_millis(ms)) }
            }
            println!("{} {} {}", r, if current { "short" } else { "relative" }, start.elapsed().as_micros());
        }
    }
}
'''

def describe(samples):
    assert len(samples) == 100 and min(samples) >= 34000
    return dict(n=len(samples), p50_us=int(statistics.median_low(samples)),
                p95_us=sorted(samples)[94], max_us=max(samples), at_least_45_ms=sum(x>=45000 for x in samples))

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    if not __debug__: p.error("Run with assertions")
    os.umask(0o077)
    versions = [x["version"] for x in tomllib.loads((ROOT/"Cargo.lock").read_text())["package"] if x["name"]=="libc"]
    assert len(versions) == 1
    source = (ROOT/"src/executor.rs").read_text()
    assert "const HOLD: u64 = 18;" in source and 'cfg!(target_os="macos") { 16 }' in source
    env = dict(os.environ, CARGO_NET_OFFLINE="true", CARGO_BUILD_JOBS="1")
    for key in ("OPENAI_API_KEY", "DEEPSEEK_API_KEY", "CARGO_TARGET_DIR"):
        env.pop(key, None)
    data = dict(relative=[], short=[])
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        (work/"Cargo.toml").write_text('[package]\nname = "input-waits"\nversion="0.1.0"\nedition="2024"\n'
                        + '[dependencies]\nlibc="=' + versions[0] + '"\n')
        (work/"src").mkdir()
        (work/"src/main.rs").write_text(SOURCE)
        (work/"src/timing.rs").write_bytes((ROOT/"src/mac/timing.rs").read_bytes())
        lines = subprocess.check_output(["cargo","run","--release","--offline","--quiet"],cwd=work,env=env,
                                        text=True,timeout=180).splitlines()
        assert len(lines)==208
        for line in lines:
            index, method, value = line.split()
            if int(index)>=4: data[method].append(int(value))
    report = dict(samples_us=data, summary={k:describe(v) for k,v in data.items()}, delays_ms=[18,16],
                  dispatched_events=0)
    with a.out.open("x") as target:
        json.dump(report,target,indent=2)
    print(json.dumps(report["summary"]))

if __name__=="__main__":
    main()
