import AppKit

/// Kept separate from the accounts view. All fields come from a narrow typed
/// settings structure and are applied together only when Save is clicked.
final class ControlsWindow: NSObject, NSWindowDelegate {
    private(set) var window: NSWindow?
    private var daily = NSTextField(), total = NSTextField()
    private var toggles = [String: NSButton]()
    private var saveButton: NSButton?
    func show(_ data: Payload) {
        if let w = window {
            w.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }
        let fields = data["fields"] as? Payload ?? [:]
        let w = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 540, height: 620),
            styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        w.title = tr("控制与费用", "Control & costs")
        w.isReleasedWhenClosed = false
        w.delegate = self
        let v = w.contentView!
        @discardableResult
        func label(
            _ text: String, _ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat,
            _ size: CGFloat = 13, _ bold: Bool = false, _ muted: Bool = false
        ) -> NSTextField {
            let a = NSTextField(wrappingLabelWithString: text)
            a.frame = NSRect(x: x, y: y, width: width, height: height)
            a.font = .systemFont(ofSize: size, weight: bold ? .semibold : .regular)
            a.textColor = muted ? .secondaryLabelColor : .labelColor
            v.addSubview(a)
            return a
        }
        func money(_ key: String) -> String { String(format: "$%.4f", (data[key] as? NSNumber)?.doubleValue ?? 0) }
        func divider(_ y: CGFloat) {
            let a = NSBox(frame: NSRect(x: 26, y: y, width: 488, height: 1))
            a.boxType = .separator
            v.addSubview(a)
        }
        let logo = NSImageView(frame: NSRect(x: 24, y: 548, width: 46, height: 46))
        logo.image =
            Bundle.main.url(forResource: "ball", withExtension: "png").flatMap { NSImage(contentsOf: $0) }
            ?? NSImage(systemSymbolName: "waveform.circle.fill", accessibilityDescription: "SayHand")
        logo.contentTintColor = .controlAccentColor
        v.addSubview(logo)
        label("SayHand", 82, 566, 300, 28, 21, true)
        let model = data["model"] as? String ?? ""
        let speech =
            (data["speech"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? ((data["hold"] as? String) ?? "")
        label(model + "   ·   " + speech, 82, 545, 330, 20, 12, false, true)
        let permission = NSButton(
            title: tr("系统权限…", "Permissions…"), target: self, action: #selector(permissionsPanel))
        permission.frame = NSRect(x: 380, y: 550, width: 140, height: 36)
        v.addSubview(permission)
        divider(530)
        label(tr("预估费用", "Estimated cost"), 26, 490, 205, 23, 16, true)
        let totals = tr("今日 ", "Today ") + money("today") + tr("    累计 ", "    Total ") + money("all")
        label(totals, 205, 489, 308, 22, 13, false, true).alignment = .right
        func amount(_ field: NSTextField, _ title: String, _ key: String, _ x: CGFloat) {
            label(title, x, 454, 110, 20)
            field.frame = NSRect(x: x + 108, y: 451, width: 110, height: 26)
            field.bezelStyle = .roundedBezel
            field.stringValue = (fields[key] as? NSNumber)?.stringValue ?? "0"
            field.alignment = .right
            field.setAccessibilityLabel(title)
            v.addSubview(field)
        }
        daily = NSTextField()
        total = NSTextField()
        amount(daily, tr("每日上限 USD", "Daily limit USD"), "daily", 26)
        amount(total, tr("累计上限 USD", "Total limit USD"), "total", 287)
        label(
            tr(
                "0 表示不限。金额按用量估算，在途请求可能产生额外费用，以服务商账单为准。",
                "0 means unlimited. Estimates may exclude pending requests. Check your provider’s bill."), 26, 402,
            487, 39, 12, false, true)
        divider(396)
        label(tr("执行与隐私", "Control & privacy"), 26, 352, 440, 25, 16, true)
        toggles = [:]
        func check(_ key: String, _ text: String, _ y: CGFloat) {
            let b = NSButton(checkboxWithTitle: text, target: nil, action: nil)
            b.frame = NSRect(x: 24, y: y, width: 490, height: 25)
            b.state = (fields[key] as? Bool) == true ? .on : .off
            b.font = .systemFont(ofSize: 13)
            v.addSubview(b)
            toggles[key] = b
        }
        let current = (data["delay"] as? NSNumber)?.doubleValue ?? 0
        let delay = String(format: "%g", current > 0 ? current : 3.0)
        let days = max(0, (data["days"] as? NSNumber)?.intValue ?? 0)
        check("fast_hold", tr("按键发言加速 · 本机实时字幕，双重识别一致时快速提交", "Faster push to talk · local captions and two-model checks"), 322)
        if data["local_speech"] as? Bool == false {
            toggles["fast_hold"]?.isEnabled = false
            toggles["fast_hold"]?.title = tr("按键发言加速 · 当前版本未包含本机语音模型", "Faster push to talk · speech models not bundled")
        }
        check("confirm_each", tr("执行每个桌面动作前都由我确认", "Require approval for each desktop action"), 295)
        check(
            "ask_first", tr("要求模型在发送、删除或支付前询问我", "Ask the model to check before sending, deleting or paying"), 268)
        check(
            "resume",
            tr("我接管后，停手 " + delay + " 秒自动继续", "Resume " + delay + " s after I stop using the keyboard or mouse"),
            241)
        check("watch", tr("实时语音模式下持续传屏，可能增加费用", "Stream screen with live speech when supported (extra cost)"), 214)
        check(
            "film", tr("在内存保留最近约 20 秒的画面变化，供回看", "Keep about 20 seconds of screen changes in memory for replay"),
            187)
        let dayText = String(days > 0 ? days : 7)
        check("history", tr("在本机保存任务记录 " + dayText + " 天", "Keep local task history for " + dayText + " days"), 160)
        label(
            tr(
                "会话中，相关画面、指令和语音可能发送给选定的服务。关闭持续传屏后，执行任务仍需按步发送截图。请提前移开敏感窗口。",
                "Tasks may send speech, commands and images to your providers. Disabling live streaming still allows task screenshots. Hide private windows before starting."
            ), 26, 89, 488, 62, 12, false, true)
        divider(80)
        let cancel = NSButton(title: tr("取消", "Cancel"), target: self, action: #selector(close))
        cancel.frame = NSRect(x: 296, y: 22, width: 105, height: 36)
        cancel.keyEquivalent = "\u{1b}"
        let save = NSButton(title: tr("保存", "Save"), target: self, action: #selector(save))
        save.frame = NSRect(x: 401, y: 22, width: 115, height: 36)
        save.keyEquivalent = "\r"
        saveButton = save
        v.addSubview(cancel)
        v.addSubview(save)
        label(tr("双按 Esc 立即停止", "Press Esc twice to stop"), 26, 28, 243, 22, 12, false, true)
        w.center()
        window = w
        w.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
    @objc func permissionsPanel() { Desktop.shared.showAccess() }
    @objc func close() { window?.close() }
    func windowWillClose(_ notification: Notification) {
        window = nil
        toggles = [:]
        send("controlsClosed")
    }
    @objc private func save() {
        func amount(_ field: NSTextField) -> Double? {
            guard let n = Double(field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)), n.isFinite,
                n >= 0
            else { return nil }
            return n
        }
        guard let d = amount(daily), let t = amount(total) else {
            error(tr("请输入非负金额。", "Enter nonnegative amounts."))
            return
        }
        var values: Payload = ["daily": d, "total": t]
        for (k, b) in toggles { values[k] = b.state == .on }
        saveButton?.isEnabled = false
        send("controlsSave", jsonString(values))
    }
    func error(_ text: String) {
        saveButton?.isEnabled = true
        guard let w = window else { return }
        let alert = NSAlert()
        alert.messageText = tr("无法保存", "Unable to save")
        alert.informativeText = text
        alert.beginSheetModal(for: w)
    }
}
