#!/usr/bin/env python3
"""Validate same-build evidence. Output only counts, versions and local test metrics."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
import re
import statistics
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]

def load(file):
    return json.loads(file.read_text())

def checksum(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def build_environment(log):
    data=log.read_text()
    mac=re.search(r"^macOS ([0-9.]+) \((arm64)\), minimum deployment ([0-9.]+)$",data,re.M)
    assert mac and "Preflight OK" in data
    result=dict(macos=mac[1],architecture=mac[2],deployment=mac[3])
    for tool,pattern in dict(sdk=r"^SDK ",swift=r"Apple Swift version ",rust=r"^rustc ",
                             cmake=r"^cmake version ",python=r"^Python ").items():
        result[tool]=re.search(pattern+r"([0-9.]+)",data,re.M)[1]
    return result

def previous_runs(root,identity,inputs,current_program):
    # Preserve failed first attempts even when a clean repeat is available.
    results=[]
    for receipt in root.glob("unit-*/receipt.json"):
        item=load(receipt)
        assert item["suite"]=="unit" and item["inputs"]==inputs and item["sha256"]==identity
        rust=receipt.parent/"rust"
        previous=dict(began=item["began"],ended=item["ended"],passed=item["passed"])
        if (rust/"test-program.sha256").exists():
            program=(rust/"test-program.sha256").read_text().split()[0]
            previous["same_test_program"]=program==current_program
            previous["counts"]={}
            previous["failures"]=[]
            for group in ("tests","ignored"):
                if not (rust/(group+".log")).exists():continue
                log=(rust/(group+".log")).read_text(errors="replace")
                match=re.search(r"^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;",log,re.M)
                if match:
                    previous["counts"][group]=dict(passed=int(match[1]),failed=int(match[2]),ignored=int(match[3]))
                previous["failures"].extend(re.findall(r"^thread '([a-zA-Z0-9_:]+)' .*panicked at ",log,re.M))
        results.append(previous)
    return sorted(results,key=lambda r:r["began"])

def extra_stops(folder,identity):
    assert (folder/"sha").read_text().split()[0]==identity
    results=[]
    for file in sorted(folder.glob("run*.log")):
        match=re.search(r"^GUARD simulated=100 p50_us=(\d+) p95_us=(\d+) max_us=(\d+) releases=(\d+) stale_input=0 stuck=0$",file.read_text(),re.M)
        assert match and int(match[2])<=100000
        results.append(dict(trials=100,p50_us=int(match[1]),p95_us=int(match[2]),max_us=int(match[3]),
                            releases=int(match[4]),stale=0,stuck=0))
    return results

def read_resampler(path):
    raw=path.read_text()
    results={}
    for line in raw.splitlines():
        if not line.startswith("rate="):continue
        m=re.fullmatch(r"rate=(\d+) exact=(\d+) reps=(\d+) cpu_us=(\d+)→(\d+) wall_us=(\d+)→(\d+) cpu_ratio=([.\d]+)",line)
        assert m,line
        rate,samples,reps,old,new,wall_old,wall_new=map(int,m.groups()[:-1])
        assert rate not in results and min(samples,old,new,wall_old,wall_new)>0
        assert reps==(11 if rate==48000 else 3)
        results[rate]=dict(bit_exact_samples=samples,repeats=reps,
            median_original_thread_us=old,median_current_thread_us=new,
            median_original_elapsed_us=wall_old,median_current_elapsed_us=wall_new)
    assert set(results)=={8000,11025,16000,22050,24000,32000,44100,48000,88200,96000,192000}
    total=sum(v["bit_exact_samples"] for v in results.values())
    assert total==1967105 and raw.rstrip().endswith(f"PASS bit-exact samples {total}")
    return dict(input_duration_seconds=2,target_hz=24000,bit_exact_samples=total,by_source_hz=results)

def read_run(folder,identity,count,continuous=False,switching=False):
    data=load(folder/"result.json")
    assert data["binary_sha256"]==identity and data["local_only"] and data["paid_requests"]==0
    assert data["starts"]==data["exit_ok"]==count
    n=data["turns"]
    assert data["completed"]==n and data["confirmed_clicks"]==n
    assert data["requests"] == 2*n+data["extra_screen_requests"]
    assert data["stale_frame_cancellations"]==data["discarded_before_peer"]+data["extra_screen_requests"]
    assert min(data["discarded_before_peer"],data["extra_screen_requests"])>=0
    assert data["images"]>=n
    if continuous:
        assert data["elapsed"]>=14400 and data["interval_seconds"]==30 and n>=475
        assert data["turns_slower_than_interval"]==0
    else:
        assert n==count
    if switching:
        assert data["alternating"] and data["extra_screen_requests"]>0 and data["forced_reply_delay_ms"]>0
    else:
        assert not data["alternating"] and data["forced_reply_delay_ms"]==0
    samples=[json.loads(row) for row in (folder/"metrics.jsonl").read_text().splitlines()]
    assert len(samples)==n and len({row["pid"] for row in samples})==count
    assert sum(row["calls"] for row in samples)==data["requests"]
    assert samples[-1]["requests"]==data["requests"] and samples[-1]["images"]==data["images"]
    assert max(row["rss_mib"] for row in samples)==data["rss_peak_mib"]
    if continuous:
        # Keep the time series visible. A single last-minus-first sample is
        # especially misleading during a cold launch or a memory purge.
        windows=[]
        for i in range(8):
            segment=[s for s in samples if min(int(s["elapsed"]//1800),7)==i]
            assert segment and all(s["elapsed"]>=0 and s["rss_mib"]>0 for s in segment)
            elapsed=sorted(s["ms"] for s in segment)
            windows.append(dict(minute=30*i,turns=len(segment),
                                median_rss_mib=round(statistics.median(s["rss_mib"] for s in segment),2),
                                median_ms=round(statistics.median(elapsed),1),
                                p95_ms=elapsed[(95*len(elapsed)-1)//100]))
        assert sum(w["turns"] for w in windows)==n
        data["half_hour_samples"]=windows
    output=(folder/"offline.log").read_text()
    assert output.count("✓ 完成")==n and output.count("→ 点击")==n and "未执行" not in output
    return data

def local_latency(folder,rows):
    """Only the nine unambiguous clicks. No converted or estimated cloud latency."""
    intervals={}
    for row in rows:
        sample=load(folder/f'{row["mode"]}-{row["case"]:02d}.json')
        assert all(sample[k]==value for k,value in row.items())
        events=sample["events"]
        assert events[0]["ev"]=="start" and events[0]["execute"] is False and events[-1]["ev"]=="exit"
        assert [ev.get("to") for ev in events if ev["ev"]=="sim"]==row["wanted"]
        if row["kind"]!="unique":continue
        first={}
        for event in events:
            first.setdefault(event["ev"],event["t"])
        said=first["said"] if "said" in first else first["heard"]
        assert said<=first["ask"]<=first["call"]<=first["sim"]<=first["step"]
        def record(name,ms):intervals.setdefault(name,[]).append(ms)
        record("launch_to_transcript",said-first["start"])
        record("transcript_to_request",first["ask"]-said)
        record("request_to_click_reply",first["call"]-first["ask"])
        record("transcript_to_click",first["sim"]-said)
        record("transcript_to_step_end",first["step"]-said)
        record("local_image_ocr",row["decisions"][0]["scan_ms"])
    result={}
    for name,values in intervals.items():
        data=sorted(values)
        assert len(data)==9 and data[0]>=0
        result[name]=dict(n=len(data),p50=data[4],p95=data[-1])
    assert len(result)==6
    return result

def read_recognition(path,digest):
    report=load(path)
    assert report["sha256"]==digest and report["paid_requests"]==0
    assert report["synthetic_voice"] and report["simulated"] and not report["natural_language_model"]
    assert report["asr"]=="vosk-model-small-cn-0.22" and report["ocr"]=="Apple Vision"
    assert report["passed"]==len(report["cases"])==44 and not report["failed"]
    by_mode={}
    for mode in ("hold","vad","stream","live"):
        rows=[r for r in report["cases"] if r["mode"]==mode]
        assert sorted(r["case"] for r in rows)==list(range(1,12))
        for row in rows:
            assert row["ok"] and not row["exit"] and not row["errors"]
            decision,=row["decisions"]
            assert decision["heard"]==row["expected"] and any(c["text"]==row["expected"] for c in row["clips"])
            if mode in ("stream","live"):
                assert len(row["clips"])==1 and row["clips"][0]["frames"]>1
            assert row["audio_connections"]=={"stream":2,"live":1}.get(mode,0)
            assert row["idle_refused"]==(mode=="stream")
            goal=row["expected"].removeprefix("请点击")
            kind="unique" if row["case"]<=9 else "absent" if row["case"]==10 else "ambiguous"
            assert kind==decision["verdict"]==row["kind"]
            assert row["layout"].count(goal)==dict(unique=1,absent=0,ambiguous=2)[kind]
            if kind=="unique":
                assert row["wanted"]==row["transitions"]==[f'picked_{row["layout"].index(goal)}']
                assert row["calls"]==["click","done"] and decision["click"]["target"].replace(" ","")==goal+"车站"
            else:
                assert not row["transitions"] and row["calls"]==["done"] and decision["click"] is None
        by_mode[mode]=dict(heard=len(rows),single_target_clicks=9,no_target_skips=1,duplicate_target_skips=1,
                           simulated_ms=local_latency(path.parent,rows))
    return dict(synthetic_voice=True,simulated_desktop=True,asr=report["asr"],ocr=report["ocr"],
                policy="exact match of a spoken city to a unique station, fixed VAD and Live routing",by_mode=by_mode)

def read_rtc(path,identity):
    report=load(path/"summary.json")
    assert report["sha256"]==identity and report["paid_requests"]==0 and report["local_only"]
    assert report["synthetic"] and report["asr"]=="vosk-model-small-cn-0.22" and report["ocr"]=="Apple Vision"
    assert not report["failed"] and report["passed"]==len(report["cases"])==22
    modes={}
    for mode in ("rtc","rejected"):
        rows=[r for r in report["cases"] if r["mode"]==mode]
        assert sorted(r["case"] for r in rows)==list(range(1,12))
        video=mode=="rtc"
        for row in rows:
            case=row["case"]
            evidence=load(path/f"{mode}-{case:02d}.json")
            assert all(evidence[k]==v for k,v in row.items())
            assert evidence["events"][0]["execute"] is False and evidence["events"][-1]["ev"]=="exit"
            assert row["ok"] and not row["exit"] and not row["errors"]
            assert row["closed"]==row["offers"]==1 and row["sessions"]==[video]
            assert row["blind"]==row["sockets"]==int(not video)
            assert row["data_ready"]==int(video)
            clip,=row["clips"]
            result,=row["decisions"]
            assert clip["text"]==row["expected"]==result["heard"] and clip["packets"]>10
            target=row["expected"].removeprefix("请点击")
            kind="unique" if case<=9 else "absent" if case==10 else "ambiguous"
            assert result["verdict"]==row["kind"]==kind
            assert row["layout"].count(target)==dict(unique=1,absent=0,ambiguous=2)[kind]
            if video:
                assert row["media"]==["audio","video"] and row["pictures"]>=2 and row["video_ocr"]==kind
                assert "connected" in row["states"] and row["states"][-1]=="closed"
                assert sorted("".join(x["text"].split()) for x in evidence["decoded"]["labels"])==sorted(s+"车站" for s in row["layout"])
            else:
                assert not row["media"] and row["pictures"]==0 and evidence["decoded"] is None
            if kind=="unique":
                assert row["wanted"]==row["moves"]==[f'picked_{row["layout"].index(target)}']
                assert row["calls"]==["click","done"]
            else:
                assert not row["moves"] and row["calls"]==["done"]
        modes[mode]=dict(cases=len(rows),closed=sum(x["closed"] for x in rows),simulated_ms=local_latency(path,rows),
                         pictures=sum(x["pictures"] for x in rows),target_hits=9,abstentions=2)
    return dict(aiortc=report["aiortc"],av=report["av"],modes=modes,synthetic=True,simulated=True)

def read_listening(path,identity):
    report=load(path/"summary.json")
    assert report["sha256"]==identity and report["paid_requests"]==0 and report["local_only"]
    assert report["synthetic"] and not report["continuous_screen"]
    assert report["cycles"]==report["closed_sessions"]==20
    assert report["source_seconds"]==14400 and report["elapsed"]>=14400
    assert report["interval"]==30 and report["session_seconds"]==720
    assert report["commands"]==report["clicks"]==480 and report["packets"]>=360000
    assert report["forced_reply_delay_ms"]==900
    assert report["alternating_sessions"]==10 and report["alternating_stale"]>0
    rows=[]
    for n in range(1,21):
        directory=path/f"run-{n:02d}"
        r=load(directory/"result.json")
        assert r["index"]==n and r["exit"]==0 and not r["errors"]
        assert r["connections"]==r["starts"]==r["closes"]==1
        assert r["forced_reply_delay_ms"]==report["forced_reply_delay_ms"]
        assert r["seconds"]==720 and r["elapsed"]>=720 and r["packets"]>=18000
        assert r["commands"]==r["clicks"]==r["completed"]==len(r["pulses"])==24
        assert 48<=r["requests"]<=48+r["stale"] and len(r["simulated_heard_to_click_ms"])==24
        assert all(b["frame"]>a["last"] for a,b in zip(r["pulses"],r["pulses"][1:]))
        events=load(directory/"events.json")
        assert events[0]["execute"] is False and events[-1]["ev"]=="exit"
        assert [e["action"] for e in events if e["ev"]=="sim"]==["click"]*24
        assert r["alternating"]==(n%2==1)
        targets=["browser","desktop"]*12 if r["alternating"] else ["browser"]*24
        assert [e.get("to") for e in events if e["ev"]=="sim"]==targets
        if r["alternating"]:assert all(e["from"]!=e["to"] for e in events if e["ev"]=="sim")
        assert all(sum(e["ev"]==key for e in events)==24 for key in ("decision","heard","step"))
        assert sum(e["ev"]=="picture_outdated" for e in events)==r["stale"]
        assert not any(e["ev"] in ("trouble","ears_error","live_error","mistake") for e in events)
        assert all(e["overruns"]==0 for e in events if e["ev"]=="mic_level")
        assert [e["action"] for e in events if e["ev"]=="call"]==["click(998, 1054)","done"]*24
        assert all(e["why"] in ("speech","next step","screen") for e in events if e["ev"]=="ask")
        rows.append(r)
    for k in ("packets","commands","clicks","requests","stale"):
        assert report[k]==sum(r[k] for r in rows)
    assert report["alternating_stale"]==sum(r["stale"] for r in rows if r["alternating"])
    assert report["rss_peak_mib"]==max(r["rss_peak_mib"] for r in rows)
    report["pulse_sessions"]=[dict(index=i,elapsed_s=r["elapsed"],packets=r["packets"],
        clicks=r["clicks"],stale=r["stale"],peak_mib=r["rss_peak_mib"],alternate=r["alternating"],
        median_click_ms=round(statistics.median(r["simulated_heard_to_click_ms"]),1))
        for i,r in enumerate(rows,1)]
    return report

def private_controls(path, identity, inputs):
    from private_encoder import isolated_sources
    run=path/"run"
    report=load(run/"report.json")
    proof=report["build"]
    assert proof["test_only"] and not proof["physical_input"] and proof["inputs"]==inputs
    assert re.fullmatch("[0-9a-f]{64}",proof["program"]) and proof["program"]!=identity
    assert hashlib.sha256("".join(isolated_sources()).encode()).hexdigest()==proof["private_bridge"]
    assert report["synthetic_input"] and report["complete"] and not report["real_desktop"]
    assert report["paid_requests"]==0
    feedback=report["feedback"]
    rows=load(run/"actions.json")
    assert len(rows)==feedback["frames"]==feedback["actions"]==feedback["step_results"]==12
    files=[run/"input"/(r["label"]+".jpg") for r in rows]
    assert all(p.is_file() and p.stat().st_size>3000 for p in files)
    assert len(set(map(checksum,files)))==feedback["unique_frames"]>=7
    assert all(not r["state"]["visible"] and not r["state"]["held"] and not r["state"]["buttons"] for r in rows)
    assert rows[-1]["state"]["saved"]==["改成周三下午见"] and rows[-1]["state"]["drops"]==1
    assert rows[-1]["state"]["wheel"]==10 and rows[-1]["state"]["scroll"]==0
    assert any("周三" in t["text"] for t in load(run/"input/ocr.json")["labels"])
    assert [r["scenario"] for r in report["consent"]]==["single","focus","replace","interrupt","stop","expired"]
    for row in report["consent"]:
        folder=run/row["scenario"]
        events=load(folder/"events.json")
        state=load(folder/"state.json")
        labels=load(folder/"ocr.json")["labels"]
        assert "用户已经同意" in "".join("".join(x["text"].split()) for x in labels)
        assert not state["visible"] and not state["active"] and not state["held"] and not state["buttons"]
        assert row["clicks"]==state["clicks"]==row["accepted"]==int(row["scenario"]=="single")
        decisions=[e for e in events if e["ev"]=="local_consent"]
        assert len(decisions)==row["recorded"] and sum(e["accepted"] for e in decisions)==row["accepted"]
        assert events[0]["ev"]=="start" and events[0]["execute"] and events[-1]["ev"]=="exit"
    probes=report["midstep"]
    expected={(n,work,cause) for n in range(1,4) for work in ("type","drag")
              for cause in ("interrupt","stop","focus","invalidated","unavailable")}
    assert len(probes)==len(expected) and {(r["run"],r["work"],r["cause"]) for r in probes}==expected
    for row in probes:
        assert row["case"]==f'mid-{row["work"]}-{row["cause"]}-{row["run"]}'
        folder=run/row["case"]
        events=load(folder/"events.json")
        state=load(folder/"state.json")
        cutoff=state["boundary"]
        assert cutoff["work"]==row["work"] and cutoff["cause"]==row["cause"]
        assert row["stuck"]==row["added_input"]==0
        assert not any(state[k] for k in ("visible","active","held","buttons","modifiers","saved"))
        assert all(cutoff[k]==state[k] for k in ("text","keys","dragX","dragY"))
        assert state["focus"]==cutoff["focus"]+int(row["cause"]=="focus")
        assert row["before"]==cutoff["events"] and row["releases"]==len(state["afterBoundary"])
        assert state["events"]==row["before"]+row["releases"]
        assert events[0]["ev"]=="start" and events[0]["execute"] and events[-1]["ev"]=="exit"
        if row["work"]=="type":
            assert state["text"]=="周三在公园" and state["keys"]==5 and state["afterBoundary"]==[]
        else:
            assert cutoff["buttons"]==16 and 195.5<=cutoff["dragX"]<515 and state["afterBoundary"]==[2]
    clock=load(path/"timing.json")
    assert clock["delays_ms"]==[18,16] and clock["dispatched_events"]==0
    for method in ("relative","short"):
        data=sorted(clock["samples_us"][method])
        stats=clock["summary"][method]
        assert len(data)==stats["n"]==100 and min(data)>=34000
        assert (data[49],data[94],data[99])==(stats["p50_us"],stats["p95_us"],stats["max_us"])
        assert sum(t>=45000 for t in data)==stats["at_least_45_ms"]
    report["delays_us"]=clock["summary"]
    return report

def collect(d,require_switching,require_audio=False,require_recognition=False,require_listening=False,require_windows=False,require_rtc=False,require_controls=False):
    if not __debug__:
        raise RuntimeError("Enable assertions for the verification program")
    app=ROOT/"dist/SayHand.app"
    digest=checksum(app/"Contents/MacOS/sayhand")
    inputs=(ROOT/"dist/build-inputs.sha256").read_text().strip()
    assert inputs==subprocess.check_output([sys.executable,"-B",ROOT/"scripts/build-fingerprint.py"],text=True).strip()
    info=plistlib.loads((app/"Contents/Info.plist").read_bytes())
    subprocess.run(["codesign","--verify","--deep","--strict",app],check=True)
    subprocess.run(["shasum","-a","256","-c","SHA256SUMS"],cwd=ROOT/"dist",check=True,stdout=subprocess.DEVNULL)
    suites=["unit","bundle","native","ui","offline","stream","soak"]
    if require_switching: suites.append("switching")
    if require_audio: suites.append("audio")
    if require_recognition: suites.append("recognition")
    if require_listening: suites.append("listening")
    if require_windows: suites.append("windows")
    if require_rtc: suites.append("rtc")
    if require_controls: suites.append("controls")
    receipts={}
    for name in suites:
        r=load(d/name/"receipt.json")
        assert r["suite"]==name and r["inputs"]==inputs and r["sha256"]==digest,name
        assert r["passed"] and r["checks"] and all(v["exit"]==0 for v in r["checks"].values()),name
        for check,entry in r["checks"].items():
            assert not entry.get("traceback"), (name,check)
            assert b"Traceback (most recent call last):" not in (d/name/(check+".log")).read_bytes(), (name,check)
        receipts[name]=dict(began=r["began"],ended=r["ended"],checks=list(r["checks"]))
    rust=d/"unit/rust"
    assert (rust/"build-inputs.sha256").read_text().strip()==inputs
    subprocess.run([sys.executable,"-B",ROOT/"scripts/verify-actions.py",rust],check=True,stdout=subprocess.DEVNULL)
    cases=load(rust/"actions.json")
    assert len(cases["positive"])==31 and cases["passed"]+cases["extra_passed"]==cases["discovered"]
    native=d/"native"
    guard_log=(native/"mac-guard-test.log").read_text()
    match=re.search(r'GUARD simulated=(\d+) p50_us=(\d+) p95_us=(\d+) max_us=(\d+) releases=(\d+) stale_input=(\d+) stuck=(\d+)',guard_log)
    guard=dict(zip(("trials","p50_us","p95_us","max_us","releases","stale","stuck"),map(int,match.groups())))
    assert guard["trials"]==100 and guard["p95_us"]<=100000 and not (guard["stuck"] or guard["stale"])
    groups=re.findall(r'^GUARD (\w+) trials=20 stop=10 handoff=10 p95_us=(\d+) max_us=(\d+)$',guard_log,re.M)
    assert len(groups)==5 and {g[0] for g in groups}=={"before_click","dragging","typing","delayed_job","same_app_window_change"}
    guard["cases"]={name:dict(stop=10,handoff=10,p95_us=int(p95),max_us=int(maximum)) for name,p95,maximum in groups}
    inp=(native/"mac-input-test.log").read_text()
    ptr=re.search(r"POINTER_TEST delivery=(\d+)/(\d+) exact=true",inp)
    assert ptr and ptr[1]==ptr[2] and "units=14/14 releases=12/12 exact=true" in inp
    grid=(native/"grid.log").read_text()
    points=[float(a) for a in re.findall(r"hits=25/25 maxErrorPt=([0-9.]+)",grid)]
    assert len(points)>=2 and max(points)<=1 and grid.count("hits=25/25 ready=true")==2*len(points)
    assert inp.count("self_pid_only grid=25/25 secondary=1 double=1 drag=1 wheel=2")==len(points)
    measurements=re.findall(r"CALIBRATE display=\d+ bounds=\(([-0-9., ]+)\) backing=([0-9.]+) hits=25/25 maxErrorPt=([0-9.]+)",grid)
    assert len(measurements)==len(points)
    sample_rows=re.findall(r"^GRID_SAMPLE display=(\d+) sample=(\d+) points=25/25 error=([0-9.eE+-]+)$",grid,re.M)
    screen_ids=re.findall(r"^CALIBRATE display=(\d+) ",grid,re.M)
    assert len(sample_rows)==grid.count("GRID_SAMPLE ")==3*len(points)
    assert len(set(screen_ids))==len(points)
    for screen_id,maximum in zip(screen_ids,points):
        measured=[(int(n),float(e)) for d_id,n,e in sample_rows if screen_id==d_id]
        assert [n for n,_ in measured]==[1,2,3]
        assert all(0<=e<=1 for _,e in measured) and max(e for _,e in measured)==maximum
    layouts=[dict(bounds=[float(x) for x in box.split(",")],scale=float(scale),max_error_points=float(error))
             for box,scale,error in measurements]
    assert all("pass=true" in (native/(lang+".log")).read_text() for lang in ("zh","en"))
    assert "created, matched and removed" in (native/"mac-keychain-test.log").read_text()
    ui=(d/"ui/ui.log").read_text()
    assert ui.count("UI_TEST_OK")==2 and ui.count("UI_PIXELS")==6
    assert "DMG_OK" in (d/"bundle/bundle.log").read_text()
    assert "OK install update rollback restore-settings" in (d/"bundle/installer.log").read_text()
    offline=d/"offline"
    routing=load(offline/"routing.json")
    routes={r["case"]:r for r in routing["cases"]}
    assert routing["sha256"]==digest and routing["loopback_origins"]==2
    assert routing["markers_in_output"]==routing["token_misroutes"]==routing["external_calls"]==0
    assert len(routes)==len(routing["cases"])==11 and "routing" in receipts["offline"]["checks"]
    assert set(routes)=={"shared-name","official-name","missing-audio","missing-vision",
                        "first","audio-401","vision-401","vision-429","audio-307","vision-307","reconnected"}
    for name,r in routes.items():
        if name in {"first","reconnected"}:
            assert (r["audio"],r["vision"],r["transitions"])==(1,2,["browser"])
        else:
            assert not r["transitions"]
        if name.startswith("audio-"):
            assert r["audio"]>0 and r["vision"]==0
        if name.startswith("vision-"):
            assert r["vision"]>0 and r["audio"]==1
        if name in {"shared-name","official-name","missing-vision","missing-audio"}:
            assert r["audio"]==r["vision"]==r["audio_warmups"]==0
            assert r["warmups"]==int(name=="missing-audio")
            assert (r["exit"]==0)==(name=="missing-audio")
    cli=load(offline/"cli.json")
    assert "BENCH_LIMIT metadata_get=1 inference=0 images=0" in (offline/"cli.log").read_text()
    speech=load(offline/"voice/summary.json")
    tasks=load(offline/"practice/summary.json")
    proto=load(offline/"fixture/summary.json")
    stream=load(d/"stream/websocket/summary.json")
    for report in (cli,speech,tasks,proto,stream):
        assert report["sha256"]==digest and not report.get("failed") and report.get("paid_requests",0)==0
    assert len(cli["cases"])==cli["passed"]>=37
    assert speech["passed"]==len(speech["cases"])==120 and all(x["ok"] for x in speech["cases"])
    assert len(tasks["passed"])==30 and all(x["simulated"] and not x["exit"] for x in tasks["passed"])
    assert {(r["mode"],r["case"]) for r in tasks["passed"]}=={(m,n) for m in ("text","hold","vad") for n in range(1,11)}
    assert len(proto["passed"])==10 and len(stream["passed"])==7
    assert "stale=500/500 release=2/2" in (offline/"cocoa.log").read_text()
    assert "revoke_before=ok release_after=ok" in (offline/"cocoa.log").read_text()
    assert "Fixture checks passed. No real task attempted." in (offline/"desktop.log").read_text()
    assert len(load(offline/"lab/dom.json"))==10
    assert "TRIAL_CONFIG_OK 6" in (offline/"trials.log").read_text()
    preview=load(offline/"preview.log")
    assert preview==load(offline/"sample/sample.json")
    assert preview["preview"] and preview["rendered"] and not preview["contacted_provider"]
    assert preview["synthetic_audio"] and not preview["private_files"] and not preview["continuous_screen"]
    assert preview["files"]==["case10_0.png","case10_1.png","voice.wav"]
    assert all((offline/"sample"/file).stat().st_size>10000 for file in preview["files"])
    catalog=load(offline/"lab/catalog.json")
    assert preview["instruction"]==catalog["cases"][9]["query"]
    uncued=load(offline/"uncued.log")
    assert uncued==load(offline/"uncued/sample.json")
    assert uncued["uncued"] and uncued["preview"] and not uncued["contacted_provider"]
    assert uncued["synthetic_audio"] and not uncued["private_files"] and uncued["continuous_screen"]
    assert uncued["frames"]=="simulator-only" and uncued["mode"]=="live"
    assert uncued["files"]==preview["files"] and uncued["instruction"]==preview["instruction"]
    for name in uncued["files"]:
        frame=offline/"uncued"/name
        assert frame.stat().st_size>10000
        assert uncued["sample_sha256"][name]==checksum(frame)
        assert preview["sample_sha256"][name]==checksum(offline/"sample"/name)
        if name.endswith(".png"):
            assert checksum(frame)!=checksum(offline/"sample"/name)
    result=dict(version=info["CFBundleShortVersionString"],build=info["CFBundleVersion"],
                binary_sha256=digest,build_inputs_sha256=inputs,local_test_receipts=receipts,
                tested_environment=build_environment(d/"bundle/doctor.log"),
                offline_results_only=True,external_model_requests=0,
                unit_passed=cases["discovered"],actions=list(cases["positive"]),
                guard_simulated=guard,calibration=dict(displays=len(points),points_per_display=25,
                maximum_error_points=max(points),stream_hits=len(points)*50,layouts=layouts,
                static_samples=len(sample_rows),static_hits=len(sample_rows)*25),self_pointer_events=int(ptr[1]),
                command_line_checks=cli["passed"],voice_clips=speech["passed"],credential_routing=routing,
                fixed_response_tasks=len(tasks["passed"]),simulated_latency_ms=tasks["simulated_latency_ms"],
                local_websocket=[item["scenario"] for item in stream["passed"]],
                local_fixtures=[item["scenario"] for item in proto["passed"]],
                restarts=read_run(offline/"restarts",digest,20),soak=read_run(d/"soak/run",digest,1,True),
                not_verified=["real provider access or performance","physical microphone conversation",
                    "30 real desktop tasks","hot unplug, lock and revoke on user desktop",
                    "clean Mac and macOS 14 runtime","Developer ID, notarization and public distribution"])
    if require_switching: result["switching"]=read_run(d/"switching/run",digest,1,True,True)
    if require_audio: result["resampler"]=read_resampler(d/"audio/resampler.log")
    if require_recognition: result["local_recognition"]=read_recognition(d/"recognition/station/summary.json",digest)
    if require_listening: result["listening"]=read_listening(d/"listening/run",digest)
    if require_rtc: result["rtc"]=read_rtc(d/"rtc/run",digest)
    if require_windows:
        assert (d/"windows/build-inputs.sha256").read_text().strip()==inputs
        lines=(d/"windows/windows.log").read_text().splitlines()
        assert lines[-1]=="cargo check OK x86_64-pc-windows-gnu --all-targets"
        assert lines[0].startswith("rustc ")
        result["windows"]=dict(target="x86_64-pc-windows-gnu",rustc=lines[0],all_targets_checked=True,
                               runtime_tested=False,warnings=sum(l.startswith("warning:") for l in lines))
    result["test_program_sha256"]=cases["test_program"]
    prior=d/"history/prior12.json"
    if prior.is_file():
        history=load(prior)
        assert history["build"]==12 and history["signed_app"]!=digest
        assert history["isolated"]["test_only"] and not history["isolated"]["physical_input"]
        assert history["isolated"]["inputs"]!=inputs
        assert history["previous_cli"]["accepted"] is False and history["previous_cli"]["count"]==2
        assert len(history["cases"])==10
        failed,=[r for r in history["cases"] if not r["pass_criteria_met"]]
        assert (failed["work"],failed["cause"],failed["after"])==("drag","focus",[2,5])
        result["previous_build_checks"]=history
    rejected=d/"offline-initial"
    if rejected.is_dir():
        review=load(rejected/"review.json")
        original=load(rejected/"receipt.json")
        assert review["hash"]==original["sha256"]==digest and original["inputs"]==inputs
        assert original["suite"]==review["suite"]=="offline" and review["accepted"] is False
        assert review["check"]=="cli" and review["count"]>0
        assert (rejected/"cli.log").read_text().count("Traceback (most recent call last):")==review["count"]
        result["previous_offline_review"]=review
    if require_controls: result["offscreen_appkit"]=private_controls(d/"controls",digest,inputs)
    result["previous_unit_suites"]=previous_runs(d,digest,inputs,cases["test_program"])
    if (d/"guard-load/sha").is_file(): result["additional_guard_runs"]=extra_stops(d/"guard-load",digest)
    return result

if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("directory",type=Path)
    ap.add_argument("--switching",action="store_true",help="also require the alternating-window 4-hour test")
    ap.add_argument("--audio",action="store_true",help="include the optional reference audio microbenchmark")
    ap.add_argument("--recognition",action="store_true",help="require the additional local ASR and OCR test")
    ap.add_argument("--listening",action="store_true",help="require 20 local 12-minute WebSocket sessions")
    ap.add_argument("--windows",action="store_true",help="require the GNU Windows cross-target check")
    ap.add_argument("--rtc",action="store_true",help="require offline H.264, Opus and audio fallback checks")
    ap.add_argument("--controls",action="store_true",help="require the additional isolated AppKit build")
    args=ap.parse_args()
    print(json.dumps(collect(args.directory.resolve(),args.switching,args.audio,args.recognition,args.listening,args.windows,args.rtc,args.controls),ensure_ascii=False,indent=2))
