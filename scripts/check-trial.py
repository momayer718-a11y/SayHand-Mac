#!/usr/bin/env python3
"""Verify the single-sample configuration offline, including normal budget limits.

Only launches the CLI prompt command. Never invokes a trial or the account.
"""
import argparse
import datetime
from decimal import Decimal
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("trial", HERE/"model-trial.py")
trial = importlib.util.module_from_spec(spec)
spec.loader.exec_module(trial)


def check_arrows():
    box=(1131,469,1201,509)
    shaft=[(1125-d,489+s) for d in range(90) for s in (-1,0,1)]
    wings=[(1125-d,489+k*(d//2)+s) for k in (-1,1) for d in range(24) for s in (-1,0,1)]
    arrow=shaft+wings
    assert trial.arrow_geometry(arrow,box)
    for bad in ([],shaft,wings,shaft+wings[:72],[(x,y-71) for x,y in arrow],
                [(x-50,y) for x,y in arrow],[(x,489) for x,_ in arrow]):
        assert not trial.arrow_geometry(bad,box)
    fake=[{"ev":"call","action":{"name":"draw"}}]
    from unittest.mock import patch
    with patch.object(trial,"arrow_drawn",return_value=True):
        assert trial.teaching_check(fake,["sample"],box)
        for bad in ([],fake+[{"ev":"step"}],fake+[{"ev":"sim"}]):
            assert not trial.teaching_check(bad,["sample"],box)


def main():
    check_arrows()
    sample=[sys.executable, "-B", HERE/"model-trial.py", "--case", "1", "--local-speech"]
    for mode in ("text","live"):
        assert subprocess.run([*sample,"--mode",mode],capture_output=True).returncode==2
    local=json.loads(subprocess.check_output([*sample,"--mode","hold"],text=True))
    assert local["preview"] and local["local_speech"] and not local["contacted_provider"]
    assert subprocess.run([*sample,"--mode","hold","--candidate-sha256","0"*64],capture_output=True).returncode==2
    assert subprocess.run([*sample,"--mode","hold","--candidate-sha256","../arbitrary",
                           "--send-sample","--additional-usd","0.01"],capture_output=True).returncode==2
    if (HERE.parent/"dist/SHA256SUMS").is_file():
        try:
            trial.verified_client("0"*64)
        except RuntimeError as e:
            assert "digest" in str(e)
        else:
            raise AssertionError("Mismatched binary accepted")
    for case, phrase in trial.SHORT.items():
        args=[sys.executable,"-B",HERE/"model-trial.py","--case",str(case),"--mode","hold","--short-command"]
        assert subprocess.run(args,capture_output=True).returncode==2
        p=json.loads(subprocess.check_output([*args,"--no-hints"],text=True))
        assert p["spoken_instruction"]==phrase and not p["contacted_provider"]
        assert p["instruction"]==trial.describe("openai","hold",case)["instruction"]
    for case,phrase in trial.LITERAL.items():
        args=[sys.executable, "-B", HERE/"model-trial.py", "--mode", "hold", "--case", str(case),
              "--literal-text", "--streaming-delay", "minimal"]
        assert subprocess.run(args,capture_output=True).returncode==2
        preview=json.loads(subprocess.check_output([*args, "--no-hints"],text=True))
        assert preview["spoken_instruction"]==phrase and preview["streaming_delay"]=="minimal"
        assert preview["instruction"]==trial.describe("openai","hold",case)["instruction"]
        assert preview["preview"] and not preview["rendered"] and not preview["contacted_provider"]
    trace = [dict(ev=ev, id=7, t=100*i, held=ev=="hold_partial", to="done" if ev=="sim" else None) for i,ev in enumerate(
        ["talk", "hold_partial", "hold_release", "hold_submitted", "said", "ask", "call", "sim"])]
    check = trial.hold_report(trace)
    assert check["one_release_one_submission"] and check["preview_while_held"]
    assert check["first_preview_ms"] == 100 and check["release_to_submit_ms"] == 100
    assert check["release_to_first_call_ms"] == 400 and check["release_to_first_change_ms"] == 500
    enriched=[trace[0],dict(ev="hold_voice",id=7,t=40),dict(trace[1],source="zh"),trace[2],
              dict(trace[3],local=True),*trace[4:7],dict(ev="hold_dispatch",t=620),trace[7]]
    measured=trial.hold_report(enriched)
    assert measured["local_final"] and measured["voice_to_preview_ms"]==60
    assert measured["release_to_request_ms"]==300 and measured["release_to_dispatch_ms"]==420
    assert measured["preview_source"]=="zh" and not measured["direct_app"]
    inert = dict(trace[-1],to=None,t=655)
    assert trial.hold_report(trace[:-1]+[inert])["release_to_first_change_ms"] is None
    assert trial.hold_report(trace[:-1]+[inert,trace[-1]])["release_to_first_change_ms"] == 500
    late = trial.hold_report([trace[0],trace[2],dict(trace[1],held=False,t=238)] + trace[3:])
    assert not late["preview_while_held"] and late["first_partial_ms"]==238 and late["first_preview_ms"] is None
    assert not trial.hold_report(trace[:2] + [dict(ev="ask")] + trace[2:])["one_release_one_submission"]
    assert not trial.hold_report(trace + trace[2:4])["one_release_one_submission"]
    assert not trial.hold_report([trace[0], dict(trace[1],id=5)] + trace[2:])["preview_while_held"]
    assert not trial.hold_report([trace[0], trace[1], dict(trace[2],id=5)] + trace[3:])["one_release_one_submission"]
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary",type=Path,default=HERE.parent/"dist/sayhand")
    args = ap.parse_args()
    exe = args.binary.resolve(strict=True)
    for value in ["0", "-1", "inf", "-Infinity", "NaN", "0.00000001", ""]:
        try:
            trial.money(value)
            raise AssertionError(value)
        except argparse.ArgumentTypeError:
            pass
    with tempfile.TemporaryDirectory() as home:
        base = Path(home)
        settings=base/"settings.toml"
        logs=base/"logs"
        logs.mkdir()
        settings.write_text('[budget]\ndaily_usd=1.15\ntotal_usd=4.0\n')
        day=datetime.date.today()
        rows=[dict(usd=2.5,at=(day-datetime.timedelta(days=1)).isoformat()),
              dict(usd=1.0,at=day.isoformat())]
        (logs/"costs.jsonl").write_text("".join(json.dumps(row)+"\n" for row in rows))
        folder, spent, limits=trial.policy(settings,logs,trial.money("0.40"))
        assert folder==logs and spent==(Decimal("1.0"),Decimal("3.5"))
        assert limits==[Decimal("1.15"),Decimal("3.90")]
        for delay in ("minimal","low"):
            changed=tomllib.loads(trial.settings("openai","hold",logs,limits,streaming_delay=delay))
            assert changed.pop("transcribe")=={"openai":{"streaming_delay":delay}}
            assert changed==tomllib.loads(trial.settings("openai","hold",logs,limits))
        for vendor, mode, delay in (("openai","text","low"),("deepseek","hold","low"),("openai","hold","invalid")):
            try:
                trial.settings(vendor,mode,logs,limits,streaming_delay=delay)
                raise AssertionError("Invalid delay override accepted")
            except ValueError:
                pass
        for invalid in [".1", "1.0"]:
            settings.write_text("[budget]\ndaily_usd=0.1\n" if invalid==".1" else "[budget]\ntotal_usd=1.0\n")
            try:
                trial.policy(settings,logs,trial.money("1.0"))
                raise AssertionError("Existing budget ignored")
            except RuntimeError:
                pass
        clean=dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin",LANG="en_US.UTF-8",HOME=home,
                   SAYHAND_HOME=home,TMPDIR=home,SAYHAND_AUDIO_FILES_ONLY="1")
        for vendor in trial.PROVIDER:
            for mode in ("text","hold","live"):
                for n in range(1,11):
                    preview=trial.describe(vendor,mode,n)
                    assert preview["exercise"]==n and preview["title"] and preview["instruction"]
                    assert preview["simulated_desktop"] and not preview["continuous_screen"]
                    assert preview["endpoint"]==trial.PROVIDER[vendor][0] and not preview["private_files"]
                    assert preview["synthetic_audio"]==(mode!="text")
                    assert bool(preview["live_mode"])==(mode=="live")
                if (vendor,mode)==("openai","live"):
                    video = tomllib.loads(trial.settings(vendor,mode,logs,limits,True))
                    assert video["live"]["watch"] is True and video["live"]["open_apps"] is False
                else:
                    try:
                        trial.settings(vendor,mode,logs,limits,True)
                    except ValueError:
                        pass
                    else:
                        raise AssertionError("Unsupported video mode accepted")
                config = trial.settings(vendor,mode,logs,limits)
                cfg=tomllib.loads(config)
                assert cfg["provider"][vendor]["url"]==trial.PROVIDER[vendor][0]
                assert cfg["live"]["watch"] is False and cfg["memory"]["keep_days"]==0
                assert cfg["model"]["max_parallel"]==1 and cfg["model"]["hedge_ms"]==0
                assert cfg["budget"]=={"daily_usd":1.15,"total_usd":3.9}
                assert bool(cfg["provider"][vendor]["live"])==(mode=="live")
                settings.write_text(config)
                result=subprocess.run([exe,"prompt","--config",settings],cwd=base,env=clean,
                        text=True,stdin=subprocess.DEVNULL,capture_output=True,timeout=25)
                assert result.returncode==0 and "macOS" in result.stdout,(vendor,mode,result.stderr[:130])
        print("TRIAL_CONFIG_OK 6 isolated prompt configurations, 60 metadata previews, budget and input checks. No provider contacted.")


if __name__=="__main__":
    main()
