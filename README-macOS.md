# SayHand for Mac

这是 [Lenfaa/SayHand](https://github.com/Lenfaa/SayHand/tree/7a3c779adc402fa5731fdbd4f8d1de0f37a43a3b) 0.2.0 的独立 Mac 移植分支。应用和命令行共用同一个 Rust 引擎。Swift 处理菜单栏、屏幕采集、输入和浮层。目标平台为 Apple Silicon、macOS 14 起。实际测试范围见[验证记录](docs/macOS-verification.md)。

**当前是本机候选版。** 文件名带 `local` 的安装包使用本机临时签名。请勿把它当作已通过 Apple 公证的发行包分发。保留系统的安全检查。

## 第一次打开

1. 打开用户「应用程序」里的 SayHand。它在菜单栏显示波形图标。首次打开可直接点「离线演示」。练习只修改示例窗口，能看到写入文字、把周一改成周三、拖动卡片和中途停止。它无需模型账号、麦克风、键鼠控制或屏幕录制。
2. 从菜单栏打开「控制与费用」，设置每日与累计美元限额。**0 代表不限额。** 建议初试打开逐步确认，关闭接管后自动继续和持续传屏。费用账本依据本地价格表和服务返回的用量估算，已发送、并发和重试的请求可能超出设定值。最终以服务商账单为准。
3. 进入「设置与账号」选择账号。首次引导也能从「继续」进入。API Key 只在本机输入。连接时会联系所选服务。没有可用账号时仍可以反复做离线演示。
4. 从「系统权限」检查屏幕录制、辅助功能、输入监控。语音输入另需麦克风。只开启所需权限，按系统要求退出并重开。命令行和 Finder 启动的 App 可能获得不同的授权。更新临时签名版本后可能要重新授权。
5. 先移开敏感窗口，准备空白测试文档。从菜单栏开启会话，在悬浮球输入文字，或按住右 Option 说话再松开。试说「写下周一上午十点开会」，再说「改为周三」。试用时全程看着屏幕。对账号、付款、发送消息、删除文件等操作请亲自检查。

更新后如果出现「正在读取本机设置」，请查看 macOS 有没有弹出钥匙串访问请求。核对请求方为 SayHand、项目为 `app.sayhand.mac.storage.v1` 后，只在系统弹窗中处理。第 16 版起，读取期间仍可使用窗口顶部的「系统权限」。如果取消了请求，等几秒再重新打开设置即可重试。

| 目的 | 默认操作 |
| --- | --- |
| 说一条指令 | 按住右 Option，说完松开 |
| 打字 | 点击悬浮球或从菜单栏选「输入指令」 |
| 开始或暂停会话 | Control + Option + Command + S |
| 确认当前请求 | 查看当前操作和目标后按 Control + Option + Command + Return，或点本机确认按钮 |
| 接管 | 人工点击、键盘输入或滚动。拖动或点击借用鼠标时也可移动鼠标接管 |
| 急停 | 连按两次 Esc，或使用停止按钮、菜单栏的停止入口 |
| 找回悬浮球 | 「显示悬浮球」或「还原悬浮球位置」 |

普通接管默认在安静约 3 秒后重新观察。需要等你再次发话时，在控制页关闭自动继续。遇到异常先急停，再检查前台窗口、设备、网络与权限。锁屏、切换显示器、停止或撤权会作废原来的操作。重新开始前要确认当前目标。

## 直接说话

从「设置与账号」的「说话方式」选择「直接说话」，保存后按 **Control + Option + Command + S** 开始或暂停会话。开启期间可以接着说下一句。用 GPT Live 时麦克风持续连接语音服务，可能持续计费。双按 Esc 停止当前任务。想关掉麦克风，请暂停会话。

第 15 版起，悬浮球分两行。上排的波形跟随麦克风音量。「已听到」表示收到了转写，「已接收」表示语音服务判断可以处理，「已提交」表示本机已经发起包含这段话的请求。服务可能合并相邻的补充，操作结果请看下排和实际窗口。下排显示正在找目标、点击、输入或等待的状态，多屏时标出正在看的屏幕编号。请求等待较久时也会显示秒数。

字幕只短暂展示最近一段转写，约 4.5 秒后清除。右键悬浮球选「隐藏语音字幕」可保留波形和状态。这个开关只影响本机浮层，无法阻止语音发送到所选服务。共用屏幕时注意旁人可见的内容。

使用 OpenAI 默认小图设置时，直接说话会针对新目标和切屏适当提高大屏画面的清晰度。点击没产生可见变化时，下一张检查图会优先采用清晰视图。仍然一次观察一块屏幕。设置过其他图片尺寸的用户沿用原值。较大的图片可能增加视觉费用，已发出的过时请求也可能计费。

## 账号与模型

| 选择 | 需要准备 | 用法与边界 |
| --- | --- | --- |
| OpenAI API | [创建项目密钥](https://platform.openai.com/api-keys)及[查看 API 账单](https://platform.openai.com/settings/organization/billing/overview) | 先验证文字和截图，再试按键转写。常听和可选传屏需要对应的模型权限 |
| ChatGPT 登录 | 在系统浏览器完成上游 OAuth 登录 | 受账号可用模型限制。文字控制和语音服务单独配置。[订阅与 API 分开计费](https://help.openai.com/en/articles/9039756-managing-billing-for-chatgpt-and-the-api-platform) |
| DeepSeek | [创建独立密钥](https://platform.deepseek.com/api_keys) | 上游配置包含图像、工具调用和转写。常听可选本地人声检测配合远端转写。实际能力视账号而定 |
| 兼容接口 | 服务地址、独立的环境变量名、模型名、协议、价格与超时 | 在配置文件填写。需支持选定的图像、工具和流式响应协议。远端须使用 HTTPS。HTTP 限本机回环地址 |

仓库内的 `gpt-6.1-terra`、`gpt-live-transcribe`、`gpt-transcribe`、`gpt-live-1.2` 和 `deepseek-flash` 都是固定上游版本中的配置名。从菜单栏选「检查 API 模型」或执行 `models --api`，会暂停应用中的会话（菜单入口）并只向当前视觉服务查询一次模型清单。已列出只说明清单包含这个名字。未列出也不能断定服务不可用。其他服务的转写和常听模型需另外检查。若提示模型不存在、权限不足或额度不足，请核对服务商后台和所选模型。没有必要把密钥发给他人。

为 OpenAI 项目使用受限 Key 时，模型列表需要 List models 的 Read，视觉推理需要 Responses 的 Write，转写需要 Audio 的 Request。完整测试实时语音和视频时还使用了 Live 的 Write、Realtime 的 Request、Decisions 的 Write。权限刚修改时可能要等待生效。遇到 `missing_scope` 先按接口错误核对权限及所属项目。[查看项目密钥](https://platform.openai.com/api-keys)与[额度和使用范围](https://developers.openai.com/api/docs/guides/chatgpt-api-credits)。

每家服务使用独立的 `key_env`。Mac 依次读取已保存的凭据、进程环境变量和设置目录里的 `.env`。已在应用中断开的账号会屏蔽后两种来源。加密文件损坏或钥匙串不允许访问时，先在本机重新连接。避免把明文密钥放入命令参数、代码库、屏幕截图或诊断日志。

## 画面、语音与记录

* 语音中途改口时，Mac 版会核对实时转写并阻止按旧内容返回的点击、键盘输入等操作。说话和收到转写有延迟。已执行的动作无法自动撤销，重要操作请打开逐步确认，需要立即停止请双按 Esc。
* 默认按住说话。常听模式可能持续发送音频。本地检测只决定哪些片段继续转写。说「停止」还依赖转写及服务响应，需要立即停止时请用双 Esc。
* `[live].watch` 默认关闭。即使关闭持续传屏，视觉决策仍可能上传选定显示器的截图、裁剪图或近期画面。注意该屏幕上的通知、文件名与其他窗口。
* `[model].film` 允许调用近期画面回看。它与持续传屏、任务历史和调试输出是不同设置。普通使用默认不把麦克风音频和连续屏幕图像保存到磁盘。
* `[session].ask_first` 是给模型的敏感操作提示。需要程序逐步拦截时打开 `confirm_each`。确认与具体动作绑定，超过 60 秒或目标发生变化要重新确认。网页内容和模型文本不能替你按下本机确认按钮。仍需人工监督点击的业务后果。
* 默认任务历史保留 7 天，日志保留 14 天，`[log].text` 默认关闭。历史可以设为 0 并从界面清理已有记录。偏好独立保存。账号身份或服务地址改变后使用另一份记录目录。

| 位置 | 内容 |
| --- | --- |
| `~/Library/Application Support/SayHand/` | 设置文件、提示词、默认值、账号密文与运行锁 |
| `Profiles/` | 按主账号隔离的任务历史和偏好 |
| `~/Library/Logs/SayHand/` | 默认日志目录，含费用账本 `costs.jsonl`。控制页显示预估汇总。自定义路径按设置解析 |
| `~/Library/Application Support/SayHand Updates/` | 本地安装记录、旧版和配置快照 |
| macOS 钥匙串中的 `app.sayhand.mac.storage.v1` | 保护凭据文件的本机随机密钥 |

## 从 Windows 或旧版迁移

1. Mac 首次打开时生成本机设置和默认提示词。可从菜单栏打开配置目录。
2. 只合并需要的模型、语言、预算、偏好及自定义提示词。保留本机快捷键，检查路径和应用名，把启动应用的指令改用应用名称或 Bundle ID。Windows 的加密凭据和会话令牌不能直接迁移，请在 Mac 上重新登录。
3. 更新前退出应用。安装器为应用和设置分别保留回退路径。恢复旧版不会自动覆盖新记录。还原设置同样先保存现场。备份文件可能含个人提示词，须私下保存。

## 构建

在项目根目录运行。需要 Apple Silicon 原生终端、Command Line Tools 或 Xcode、匹配 SDK、Rust、Python 3 及 CMake。当前验证的具体版本由 `scripts/doctor.sh` 显示。建议使用 Rust 1.100.1。完整测试套件需要 Python 3.11 或更高版本及 `websockets==16.0`。构建采用锁定依赖，首次获取依赖需要网络。

```bash
# 仅当电脑没有可用的 CMake
python3 -m venv .build/tools
.build/tools/bin/python -m pip install cmake==4.5.2

source scripts/env.sh
scripts/doctor.sh
cargo fetch --locked --target aarch64-apple-darwin
CARGO_BUILD_JOBS=1 scripts/package.sh
scripts/verify-bundle.sh
```

`scripts/native.sh` 对有重复 SwiftBridging 模块的旧版 CLT 使用进程内文件映射，保留系统 SDK 原样。构建时仅生成 Mac 版默认配置和提示词，用户修改的文件不会被平台替换脚本重写。Apple Silicon 应用内含 CLI，依赖系统框架和已链接的代码库。第三方许可和 MIT 许可位于应用的 `Contents/Resources` 目录。

## 安装、升级与回退

```bash
python3 scripts/install.py install
python3 scripts/install.py verify
python3 scripts/install.py list
```

同一路径再次安装会验证现有版本的收据，并保存旧版和配置。运行中或由其他来源安装的同名副本不会被强行替换。安装器只管理本账号下的 `~/Applications/SayHand.app`。也可从本地 DMG 手动拖入应用程序目录，再按实际安装路径运行。请保持一个固定副本。

```bash
# 使用 list 中标有 bundle 或 settings 的实际快照名分别执行
python3 scripts/install.py rollback <快照名>
python3 scripts/install.py restore-settings <快照名>
# 将受管理的应用移至本地备份
python3 scripts/install.py remove
```

卸载默认保留用户数据。如需彻底清理，先断开账号、退出登录、撤销系统权限。确认不再需要回退后再从 Finder 清理设置、日志、个人快照，在钥匙串访问中移除上述条目。删除该条目会使依赖它的凭据密文无法恢复。

## 命令行

```bash
SH="$HOME/Applications/SayHand.app/Contents/MacOS/sayhand"
"$SH" --help
"$SH" mac-practice
"$SH" mac-self-test
"$SH" permissions
"$SH" mic --wav /path/to/sample.wav
```

* `guide` 重看引导，`check` 本地预检，`prompt` 打印提示词和工具定义，`speed` 改速度配置，`restore` 备份并恢复默认设置。
* `login`、`logout`、`models` 面向订阅登录。登录与列模型可能联网。不要把个人账号用在自动回归上。
* `mic` 单独使用时会尝试启用麦克风。`mic --wav` 只读取本地 PCM16 文件。测试环境可设置 `SAYHAND_AUDIO_FILES_ONLY=1` 防止打开麦克风。
* `cursor`、`annotate-demo` 用于演示指针与标注。`annotate-demo --png <目录>` 可导出图片。请避免覆盖已有文件。
* `run` 默认记录拟执行的动作，`--execute` 才允许实际操作。模拟桌面 `--sim` 不能和实际执行混用。**仅模拟桌面仍可能连接付费服务。** 离线测试请使用下列自带的本机模拟服务。
* `bench` 会向选定模型发送测试图片，可能计费。须先核定账号、用量与预算。

[验证命令、动作清单与验收边界](docs/macOS-verification.md) · [上游中文说明](README.md) · [Upstream English guide](README.en.md) · [MIT](LICENSE)
