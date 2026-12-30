#!/usr/bin/env python3
"""Exercise the packaged CLI in a private home with only loopback test data.

This never signs in to an account and never records or sends real screen/audio.
Use --cursor only on an available display. It draws a temporary pointer overlay.
The guide is covered by check-ui.sh in a separate GUI fixture.
"""
import argparse
import hashlib
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
import time
from offline_run import LocalModel, ROOT, TOKEN


class CheckedServer(http.server.ThreadingHTTPServer):
    def handle_error(self, request, client_address):
        self.failures += 1
        super().handle_error(request, client_address)


class Catalog(LocalModel):
    def do_GET(self):
        server = self.server
        assert self.headers["Authorization"] == "Bearer " + TOKEN
        assert int(self.headers.get("Content-Length", "0")) == 0
        if self.path == "/v1/models/gpt-6.1-terra":
            # bench warms the named model before checking its estimate.
            # This is a metadata GET, not a screenshot or inference request.
            server.warmups += 1
            status, content = 200, b'{"id":"gpt-6.1-terra"}'
        else:
            assert self.path == "/v1/models", self.path
            server.gets += 1
            status, content = server.catalog
        self.send_response(status)
        if status == 302:
            self.send_header("Location", "/should-not-follow")
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        try:
            self.wfile.write(content)
        except (ConnectionResetError, BrokenPipeError):
            pass


def run(exe, home, show_cursor):
    env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", HOME=str(home), TMPDIR=str(home), SAYHAND_AUDIO_FILES_ONLY="1",
               SAYHAND_HOME=str(home), LANG="en_US.UTF-8")
    results = []

    def check(label, *args, ok=True, contains=(), timeout=25):
        start = time.monotonic()
        p = subprocess.run([str(exe), *map(str, args)], cwd=home, env=env,
                           stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, timeout=timeout)
        stdout = p.stdout.decode(errors="replace")
        assert TOKEN not in stdout, label + " credential printed"
        assert p.returncode >= 0 and (p.returncode == 0) == ok, (label, p.returncode, stdout[:180])
        for phrase in contains:
            assert phrase in stdout, (label, phrase, stdout[:180])
        results.append(dict(name=label, expected_exit=p.returncode, ms=round(1000*(time.monotonic()-start))))
        print("OK", label, flush=True)
        return stdout

    # Older builds treated mic --wav as a physical microphone request.
    # Require the first Mac build that actually dispatches the file branch.
    check("help", "--help", contains=["macOS", "mac-practice", "--sim-stdin", "bench", "mic [--wav 文件]", "mac-guard-test", "models --api"])
    check("device-discovery", "check", contains=["麦克风", "快捷键", "Esc Esc", "未设置"])
    check("permissions-read-only", "permissions")
    settings = home/"settings.toml"
    assert settings.is_file() and not (settings.stat().st_mode & 0o077)
    cfg = settings.read_text()
    for required in ['right_alt', 'ctrl+option+cmd+s', 'ctrl+option+cmd+enter']:
        assert required in cfg, required
    for model in ["openai", "deepseek"]:
        prompt = check("prompt-"+model, "prompt", "--provider", model, contains=["macOS", "cmd"])
        for leftover in ["Windows", "开始菜单", "win+r", "alt+f4"]:
            assert leftover not in prompt, (model, leftover)
    check("login-invalid-no-browser", "login", "--invalid", ok=False, contains=["未知参数"])
    check("logout-empty", "logout", contains=["未登录"])
    check("models-no-account", "models", ok=False, contains=["未登录"])
    check("speed-normal", "speed", "normal", contains=["normal"])
    normal = settings.read_text()
    check("speed-fast", "speed", "fast", contains=["fast"])
    assert settings.read_text() != normal
    check("speed-invalid", "speed", "invalid", ok=False, contains=["normal"])
    settings.write_text(settings.read_text()+"\n# offline-config-roundtrip\n")
    check("restore-backup", "restore", contains=["已恢复"])
    assert "# offline-config-roundtrip" not in settings.read_text()
    assert any("# offline-config-roundtrip" in p.read_text() for p in home.glob("backup-*/settings.toml"))
    sim = ROOT/"testdata"/"sim"/"sim.json"
    check("sim-reject-execute", "run", "--sim", sim, "--execute", ok=False, contains=["不能与"])
    check("sim-reject-fake-touch-with-execute", "run", "--touch-at", "300:10,10", "--execute",
          "--sim", sim, ok=False, contains=["不能与"])
    check("sim-reject-bad-audio", "run", "--sim", sim, "--wav", "missing.wav", "--sim-stdin",
          ok=False, contains=["--sim-stdin"])
    wav = home/"sample.wav"
    subprocess.run(["/usr/bin/say", "-v", "Tingting", "-r", "190", "-o", str(wav),
                    "--file-format=WAVE", "--data-format=LEI16@24000", "请点击模拟桌面上的测试按钮。"],
                   check=True, timeout=25, env=env)
    check("mic-wav", "mic", "--wav", wav, contains=["24000", "peak", "offline"])
    check("mic-missing", "mic", "--wav", home/"missing.wav", ok=False)
    invalid = home/"invalid.wav"
    raw = bytearray(wav.read_bytes())
    offset = raw.index(b"fmt ") + 12
    raw[offset:offset+4] = bytes(4)
    invalid.write_bytes(raw)
    check("mic-invalid-rate", "mic", "--wav", invalid, ok=False, contains=["采样率"])
    invalid.write_bytes(wav.read_bytes()[:-16])
    check("mic-truncated", "mic", "--wav", invalid, ok=False, contains=["不完整"])
    check("logout-reject-invalid", "logout", "--oops", ok=False, contains=["未知参数"])
    check("restore-reject-invalid", "restore", "--oops", ok=False, contains=["未知参数"])
    check("restore-protect-custom", "restore", "--config", home/"my.toml", ok=False, contains=["未修改"])
    art = home/"examples"
    check("annotations-png", "annotate-demo", "--png", art, timeout=90)
    pics = list(art.rglob("*.png"))
    assert len(pics) == 27, len(pics)
    for p in pics:
        with p.open("rb") as f:
            assert f.read(8) == b"\x89PNG\r\n\x1a\n", p.name
            assert p.stat().st_size > 100
    if show_cursor:
        check("cursor-overlay", "cursor", contains=["slow", "fast", "in a row"], timeout=100)

    with CheckedServer(("127.0.0.1", 0), Catalog) as server:
        server.failures = server.warmups = 0
        server.requests = server.completed = server.images = 0
        server.cv = threading.Condition()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            env["SAYHAND_FAKE_TOKEN"] = TOKEN
            config = home/"bench.toml"
            config.write_text(f"""[app]
proxy="none"
[model]
provider="openai"
[provider.openai]
url="http://127.0.0.1:{server.server_port}/v1"
auth="api_key"
key_env="SAYHAND_FAKE_TOKEN"
live=""
small_height=0
[budget]
total_usd=1.0
[log]
dir="private-bench-logs"
text=false
""")
            server.gets = 0
            command = ["models", "--api", "--config", config]
            check("catalog-bad-args", *command, "--unexpected", ok=False)
            assert server.gets == 0
            server.catalog = (200, json.dumps({"data": [{"id": "gpt-6.1-terra"}, {"id": TOKEN},
                                                         {"id": "gpt-live-transcribe"}]}).encode())
            value = check("catalog-match", *command, contains=["gpt-6.1-terra", "gpt-live-transcribe", "gpt-transcribe"])
            assert ("已列出" in value and "未列出" in value) or ("Listed" in value and "Not listed" in value)
            for status in (302, 401, 403, 429, 500):
                server.catalog = (status, TOKEN.encode())
                check("catalog-http-"+str(status), *command, ok=False, contains=["HTTP "+str(status)])
            server.catalog = (200, TOKEN.encode())
            check("catalog-bad-json", *command, ok=False)
            server.catalog = (200, b"x"*(2*1024*1024+1))
            check("catalog-size-limit", *command, ok=False)
            assert server.gets == 8 and server.requests == 0
            config.write_text(config.read_text().replace("SAYHAND_FAKE_TOKEN", "OPENAI_API_KEY"))
            check("catalog-wrong-credential-origin", *command, ok=False)
            assert server.gets == 8
            config.write_text(config.read_text().replace("OPENAI_API_KEY", "SAYHAND_FAKE_TOKEN"))
            images = home/"images"
            images.mkdir()
            shutil.copyfile(sim.parent/"desktop.png", images/"desktop.png")
            targets = home/"targets.json"
            args = ["bench", targets, images, "--limit", "1", "--config", config]
            task = dict(key="test", instr="在模拟桌面点击测试目标", box=[988, 1036, 1028, 1076])
            targets.write_text(json.dumps({"desktop": [task, dict(task, box=[1, 2])]}))
            check("bench-reject-incomplete-box", *args, ok=False, contains=["目标框"])
            (images/"outside.png").symlink_to(sim.parent/"desktop.png")
            targets.write_text(json.dumps({"outside": [task]}))
            check("bench-reject-other-path", *args, ok=False, contains=["指定目录"])
            assert server.requests == server.warmups == 0
            targets.write_text(json.dumps({"desktop": [task, task]}))
            normal_config = config.read_text()
            config.write_text(normal_config.replace("total_usd=1.0", "total_usd=0.0000001"))
            check("bench-halts-at-budget", *args, contains=["达到费用上限"])
            assert server.warmups == 1 and server.requests == server.images == 0
            print("BENCH_LIMIT metadata_get=1 inference=0 images=0", flush=True)
            config.write_text(normal_config)
            check("bench-loopback", *args, contains=["命中 1/1"])
            assert (server.requests, server.images, server.completed) == (1, 1, 1)
            assert server.warmups == 2 and server.gets == 8 and not server.failures
        finally:
            server.shutdown()
    assert server.failures == 0
    for file in home.rglob("*"):
        if not file.is_symlink() and file.is_file() and file.suffix in (".log", ".jsonl", ".toml", ".md", ".txt"):
            assert TOKEN.encode() not in file.read_bytes(), file.name
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT/"dist"/"sayhand")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--cursor", action="store_true")
    args = parser.parse_args()
    exe = args.binary.resolve(strict=True)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="sayhand-cli-") as home:
        cases = run(exe, Path(home).resolve(), args.cursor)
    report = dict(sha256=hashlib.sha256(exe.read_bytes()).hexdigest(), passed=len(cases),
                  cases=cases, paid_requests=0, mac_screen_capture=False, physical_microphone=False)
    if args.out:
        args.out.write_text(json.dumps(report, indent=2)+"\n")
    print("CLI_OK", len(cases), report["sha256"])


if __name__ == "__main__":
    main()
