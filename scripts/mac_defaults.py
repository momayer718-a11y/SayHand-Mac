"""Derive untouched first-run files for Mac from the pinned upstream defaults.

Only build artifacts are transformed. User-edited prompts are never filtered.
"""
from pathlib import Path
import re, sys
root = Path(__file__).resolve().parents[1]
base = root / "defaults"
dest = Path(sys.argv[1]) / "defaults"
replacements = [
    ("Windows PC","Mac"), ("Windows","macOS"),
    ("按 win、打名字、回车，一次做完。名字用这台电脑的开始菜单里的叫法。","按应用的确切名称启动或切换到它。也可以使用应用的 bundle ID。"),
    ("开始菜单","应用程序目录"), ("Start menu","Applications folder"),
    ("右上角的关闭小叉","左上角的关闭按钮"), ("回收站","废纸篓"), ("记事本","文本编辑"),
    ("ctrl+end","cmd+down"), ("ctrl+","cmd+"), ("alt+f4","cmd+w"), ("win+r","cmd+space"),
    ("按住 Ctrl","按住 Command"), ('"keys":"ctrl"','"keys":"cmd"'),
    (r"%USERPROFILE%\.sayhand","~/Library/Application Support/SayHand"),
    ("this PC","this Mac"),("the PC","the Mac"),("user's PC","user's Mac"), ("f1-f24", "f1-f20"),
]
for f in base.rglob("*"):
    if not f.is_file(): continue
    dest_path = dest / f.relative_to(base)
    dest_path.parent.mkdir(parents=True,exist_ok=True)
    s = f.read_text(encoding="utf-8")
    if "prompts" in f.parts:
        s=re.sub(r"^- 程序这次不是以管理员身份启动的。.*$", "- macOS 权限由用户在系统设置中授予。遇到锁屏、隐私授权或受保护的窗口时停下，请用户亲自处理，无需管理员身份。",s,flags=re.M)
        if f.name=="system.md":
            s=s.replace("你不能出声。","你不能出声。使用 Mac 快捷键，Command 写作 cmd，Option 写作 option，Control 写作 ctrl。仅通过 open_app 打开应用。")
    for a,b in replacements:
        if "prompts" not in f.parts and a in ("ctrl+","ctrl+end","win+r","alt+f4"): continue
        s=s.replace(a,b)
    if f.name=="settings.toml":
        s=s.replace('[session]', '[session]\nfast_hold = true                  # local captions and dual-verified push-to-talk when bundled\nconfirm_each = false              # ask locally before each desktop action on macOS')
        s=s.replace('ctrl+alt, ctrl+win, alt+shift','ctrl+option, ctrl+cmd, option+shift')
        s=s.replace('talk    = "f8"','talk    = "right_alt"').replace('toggle  = "ctrl+alt+shift+f9"', 'toggle  = "ctrl+option+cmd+s"').replace('confirm = "ctrl+alt+shift+enter"', 'confirm = "ctrl+option+cmd+enter"')
        s=s.replace('log directory beside','log directory near').replace('relative to this file','default: ~/Library/Logs/SayHand, custom paths relative to settings.toml')
        s=s.replace('insert, home, end, pageup, pagedown, pause, scrolllock, printscreen, menu,','insert, home, end, pageup, pagedown,')
    if f.name in ("设置说明.md","SETTINGS.md"):
        s=s.replace(chr(92),"/").replace("托盘图标","菜单栏的波形图标").replace("tray icon","menu bar icon")
        s=s.replace("`f24`","`f20`").replace("`pause`、`scrolllock`、`printscreen`、`menu`、","").replace("`pause`, `scrolllock`, `printscreen`, `menu`, ","")
        s=s.replace('ctrl+alt+shift+f9','ctrl+option+cmd+s').replace('ctrl+alt+shift+enter','ctrl+option+cmd+enter').replace('"f8"','"right_alt"')
        s=s.replace("ctrl+win","ctrl+cmd").replace("alt+shift","option+shift").replace("ctrl+alt","ctrl+option")
        if f.name=="设置说明.md":
            s=s.replace("运行日志的位置，相对于 `settings.toml`。","默认写入 `~/Library/Logs/SayHand`。其他相对路径以配置文件目录为准。")
            s=s.replace("### [session]","### [session]\n\n- `confirm_each` 默认为 false。开启后，每一项桌面操作都需本机确认，确认在 60 秒后或目标变化时失效。")
            s+="\n\n## Mac 上的账号与隐私\n\n右 Option 对应 `right_alt`。不同主账号的历史和偏好分开保存在 `Profiles/`，更新密钥后会使用新的记录目录。兼容服务请为不同服务器配置独立的 `key_env`。使用 HTTPS，本机回环服务也支持 HTTP。\n"
        else:
            s=s.replace("where the logs are, relative to `settings.toml`.","the default path is `~/Library/Logs/SayHand`. Resolve other relative paths beside the settings file.")
            s=s.replace("### [session]","### [session]\n\n- `confirm_each` defaults to false. When enabled, desktop actions need local approval. Approval expires after 60 seconds or when the target changes.")
            s+="\n\n## Accounts on Mac\n\nRight Option is `right_alt`. History and preferences are scoped to the primary account in `Profiles/`. Changing the key starts a new profile. Use a separate `key_env` for each service and HTTPS except on loopback.\n"
    dest_path.write_text(s,encoding="utf-8")
