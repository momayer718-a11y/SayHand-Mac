SayHand for Mac
基于 Lenfaa/SayHand 7a3c779 独立适配。保留上游 MIT 许可，详情见应用资源目录。

1. 将 SayHand.app 放到“应用程序”目录，用固定路径打开。菜单栏的波形图标可进入设置或退出。
2. 第一次可先选择“离线演示”，无需账号或系统权限。要用语音控制，从“设置与账号”选择视觉服务与语音方式。密钥只在本机填写。可在“系统权限”检查屏幕录制、辅助功能与输入监控。语音另需麦克风。授权后，系统可能要求退出并重新打开。
3. 打开空白测试文档。可点悬浮球输入，或按住右 Option 说话。上排随转写更新字幕，松开后提交这一条。下排显示正在执行的操作。执行期间可再按住说下一条，普通指令依次执行。右键悬浮球可隐藏字幕。选择“直接说话”后麦克风持续开启，可能持续计费。默认开启会话的快捷键是 Control + Option + Command + S。
   含本机模型的版本默认开启“按键发言加速”。说话时会先显示临时字幕。松键后，两套本机识别结果一致的常用指令可直接提交。结果冲突、改口和需要确认的指令会等待服务端转写。可在“控制与费用”中关闭加速。按键期间仍可能发送语音并产生费用。
4. 双按 Esc 或点停止按钮结束任务。人工点击、键盘或滚轮可以接管。高风险操作请全程监督。打开设置会暂停会话。配置可开启逐步确认。
5. 会话可能发送画面、语音、指令、操作记录与相关偏好到选定服务。开始前移开敏感窗口，先在“控制与费用”中设置每日和累计费用上限。0 表示不限制。关闭持续传屏后，视觉任务仍会按需上传截图。账本仅供估算，服务商实际计费为准。
6. 配置位于 ~/Library/Application Support/SayHand，默认日志位于 ~/Library/Logs/SayHand。命令行程序在应用内 Contents/MacOS/sayhand。用 --help 查看命令。
7. 文件名带 local 的包只做了本机临时签名，未公证，不适合分发。更新前退出程序并保留旧版与配置副本，回退时恢复对应副本。不要绕过系统安全提示。

Start with Offline practice. It uses a private exercise window and needs no API key.
Choose a provider in Settings, review System Permissions, and use a blank test document.
Hold Right Option to preview speech and release to submit. Hold again while a task runs to queue the next command. Double Escape stops the task and clears queued speech.
Full builds can preview captions locally. Two matching final results can speed up common commands on release. Turn this off in Controls & Costs. The configured speech service can still receive and bill for audio.
Screen images and speech can be sent to the selected providers. Set both spending limits before starting. Zero means unlimited. A visual task can upload screenshots even when screen streaming is off.
A package labelled local is ad hoc signed and has not been notarized.
