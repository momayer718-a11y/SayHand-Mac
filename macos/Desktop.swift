import AppKit
@preconcurrency import WebKit

final class Desktop: NSObject, NSApplicationDelegate, NSMenuDelegate {
    static let shared = Desktop()
    let settings = Preferences(), access = AccessWindow(), controls = ControlsWindow(), hud = HUD(),
        pointer = PointerPanel()
    var pageReady = false
    private var practice: Process?
    private var status: NSStatusItem?
    private var checking = false
    private var paused = true
    private var gui = false
    private var shuttingDown = false
    private var smoke = false
    private var lastHealth: Bool?
    private var monitor: Timer?
    private var cost = ""
    func start(_ guiMode: Bool) {
        gui = guiMode
        hud.gui = guiMode
        smoke = UITest.enabled
        if smoke {
            NSApp.appearance = NSAppearance(
                named: ProcessInfo.processInfo.environment["SAYHAND_UI_STYLE"] == "dark" ? .darkAqua : .aqua)
        }
        NSApp.setActivationPolicy(.accessory)
        NSApp.delegate = self
        if gui {
            status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
            status?.button?.image = NSImage(
                systemSymbolName: "waveform.circle", accessibilityDescription: "SayHand")
            status?.button?.toolTip = "SayHand"
            let menu = NSMenu()
            menu.delegate = self
            status?.menu = menu
            let edit = NSMenu()
            for (title, key, action) in [
                ("Cut", "x", "cut:"), ("Copy", "c", "copy:"), ("Paste", "v", "paste:"),
                ("Select All", "a", "selectAll:"), ("Undo", "z", "undo:"),
            ] {
                edit.addItem(withTitle: title, action: NSSelectorFromString(action), keyEquivalent: key)
            }
            let main = NSMenu()
            main.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
            NSApp.mainMenu = main
        }
        let wc = NSWorkspace.shared.notificationCenter
        for n in [
            NSWorkspace.willSleepNotification, NSWorkspace.screensDidSleepNotification,
            NSWorkspace.sessionDidResignActiveNotification,
        ] {
            wc.addObserver(self, selector: #selector(suspend), name: n, object: nil)
        }
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(suspend), name: NSNotification.Name("com.apple.screenIsLocked"), object: nil)
        NotificationCenter.default.addObserver(
            self, selector: #selector(suspend), name: NSApplication.didChangeScreenParametersNotification,
            object: nil)
        monitor = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            guard let self, self.hud.working || hasScreen() else { return }
            let ok = CGPreflightScreenCaptureAccess() && AXIsProcessTrusted() && CGPreflightPostEventAccess()
            if self.lastHealth == true && !ok { self.suspend() }
            self.lastHealth = ok
        }
        if smoke {
            DispatchQueue.main.asyncAfter(deadline: .now() + 35) { [weak self] in
                if self?.shuttingDown == false {
                    print("UI_TEST_TIMEOUT")
                    send("quit")
                }
            }
        }
        NSApp.run()
        monitor?.invalidate()
        wc.removeObserver(self)
        DistributedNotificationCenter.default().removeObserver(self)
        NotificationCenter.default.removeObserver(self)
        if let status { NSStatusBar.system.removeStatusItem(status) }
    }
    @objc func suspend() {
        invalidateScreen()
        send("invalidated")
    }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if !gui || shuttingDown { return .terminateNow }
        send("quit")
        return .terminateCancel
    }
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if gui { send("settings") }
        return true
    }
    func stop() {
        shuttingDown = true
        hud.cancel()
        settings.window?.close()
        if let p = practice, p.isRunning { p.terminate() }
        invalidateScreen()
        NSApp.stop(nil)
        if let e = NSEvent.otherEvent(
            with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
            context: nil, subtype: 0, data1: 0, data2: 0)
        {
            NSApp.postEvent(e, atStart: false)
        }
    }
    func showPractice() {
        send("pause")
        if let p = practice, p.isRunning {
            NSRunningApplication(processIdentifier: p.processIdentifier)?.activate(options: [])
            return
        }
        guard let exe = Bundle.main.executableURL else { return }
        let process = Process()
        process.executableURL = exe
        process.arguments = chineseUI ? ["mac-practice"] : ["mac-practice", "--en"]
        process.environment = ["PATH": "/usr/bin:/bin", "HOME": NSHomeDirectory()]
        send("exercise", "1")
        practice = process
        process.terminationHandler = { [weak self] finished in
            DispatchQueue.main.async {
                guard let self, self.practice === finished else { return }
                self.practice = nil
                send("exercise", "0")
            }
        }
        do { try process.run() } catch {
            practice = nil
            send("exercise", "0")
            hud.note(error.localizedDescription)
        }
    }
    func showAccess() {
        send("accessOpen")
        access.show()
    }
    func popup() { status?.button?.performClick(nil) }
    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        func item(_ title: String, _ name: String, _ key: String = "", enabled: Bool = true) {
            let i = menu.addItem(withTitle: title, action: #selector(choose(_:)), keyEquivalent: key)
            i.target = self
            i.representedObject = name
            if !enabled { i.action = nil }
        }
        item(
            "SayHand  ·  "
                + (hud.working ? (paused ? tr("已暂停", "Paused") : tr("已就绪", "Ready")) : tr("未连接", "Offline")), "",
            enabled: false)
        if !cost.isEmpty { item(cost, "", enabled: false) }
        menu.addItem(.separator())
        item(tr("输入指令…", "Type a command…"), "type")
        item(paused ? tr("开始会话", "Start session") : tr("暂停会话", "Pause session"), paused ? "resume" : "pause")
        item(tr("停止当前任务   Esc Esc", "Stop task   Esc Esc"), "stop")
        item(hud.hidden ? tr("显示悬浮球", "Show bubble") : tr("隐藏悬浮球", "Hide bubble"), hud.hidden ? "show" : "hide")
        menu.addItem(.separator())
        item(tr("设置与账号…", "Settings & accounts…"), "settings", ",")
        item(hud.hideLiveText ? tr("显示语音字幕", "Show live captions") : tr("隐藏语音字幕", "Hide live captions"), "captions")
        item(tr("还原悬浮球位置", "Reset bubble position"), "resetPosition")
        item(tr("离线演示…", "Offline practice…"), "practice")
        item(tr("控制与费用…", "Control & costs…"), "controls")
        item(tr("系统权限…", "System permissions…"), "permissions")
        item(checking ? tr("正在核对模型…", "Checking models…") : tr("检查 API 模型…", "Check API models…"),
             "modelCheck", enabled: !checking)
        item(tr("打开配置目录", "Show configuration folder"), "folder")
        item(tr("重新加载", "Reload"), "reload")
        menu.addItem(.separator())
        item(tr("退出 SayHand", "Quit SayHand"), "quit", "q")
    }
    @objc func choose(_ i: NSMenuItem) {
        guard let name = i.representedObject as? String else { return }
        switch name {
        case "captions": hud.toggleLiveText()
        case "resetPosition": hud.resetPosition()
        case "practice": showPractice()
        case "type": hud.typeNow()
        case "folder": send("folder")
        case "modelCheck":
            guard !checking else { return }
            checking = true
            send("modelCheckBegin")
            let prompt = NSAlert()
            prompt.messageText = tr("检查 API 模型", "Check API models")
            prompt.informativeText = tr(
                "会话已暂停。仅向当前视觉服务查询模型清单。不会调用模型、发送语音或截图，也不会查询其他服务。",
                "The session has been paused. Only the current vision service will receive a request for its model list. No inference, audio or screenshots.")
            prompt.addButton(withTitle: tr("查询清单", "Check models"))
            prompt.addButton(withTitle: tr("取消", "Cancel"))
            if prompt.runModal() == .alertFirstButtonReturn {
                send("modelCheckRun")
            } else {
                checking = false
                send("modelCheckEnd")
            }
        case "permissions": showAccess()
        case "resume":
            if practice?.isRunning == true {
                showPractice()
            } else if !hud.working {
                send("settings", "account")
            } else if !CGPreflightScreenCaptureAccess() || !AXIsProcessTrusted() {
                showAccess()
            } else {
                send(name)
            }
        default: send(name)
        }
    }
    func receive(_ name: String, _ data: Any) {
        let obj = data as? Payload ?? [:]
        let text = data as? String ?? ""
        switch name {
        case "quit": stop()
        case "state":
            if let lang = obj["lang"] as? String { chineseUI = lang == "zh" }
            paused = obj["paused"] as? Bool ?? true
            hud.working = obj["running"] as? Bool ?? false
            hud.hidden = obj["hidden"] as? Bool ?? false
            if hud.working {
                hud.off = false
                hud.trouble = [:]
            }
            status?.button?.image = NSImage(
                systemSymbolName: paused ? "waveform.circle" : "waveform.circle.fill",
                accessibilityDescription: "SayHand")
            hud.update()
        case "controls": controls.show(obj)
        case "controlsSaved":
            controls.close()
            hud.note(tr("设置已保存", "Settings saved"))
        case "controlsError": controls.error(text)
        case "settings": settings.display(text)
        case "settingsClose": settings.window?.close()
        case "settingsFocus":
            settings.window?.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            if !text.isEmpty { settings.receive(["say": "go", "page": text]) }
        case "web":
            settings.receive(obj)
            if smoke && obj["say"] as? String == "state" { verifyPage() }
        case "grab": settings.setGrab(data as? Bool ?? false)
        case "copy":
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        case "paste":
            if let value = NSPasteboard.general.string(forType: .string), value.utf8.count <= 8192 {
                settings.receive(["say": "pasted", "text": value])
            }
        case "open":
            if let u = URL(string: text), u.scheme == "https" { NSWorkspace.shared.open(u) }
        case "folder": NSWorkspace.shared.open(URL(fileURLWithPath: text, isDirectory: true))
        case "beep": NSSound.beep()
        case "modelReport":
            let report = NSAlert()
            report.messageText = tr("API 模型检查", "API model check")
            report.informativeText = text
            report.runModal()
            checking = false
            send("modelCheckEnd")
        case "alert":
            let alert = NSAlert()
            alert.messageText = "SayHand"
            alert.informativeText = text
            if let w = settings.window { alert.beginSheetModal(for: w) } else { alert.runModal() }
        case "engine":
            hud.off = obj["state"] as? String == "off"
            hud.trouble = obj["error"] == nil ? [:] : obj
            hud.face = [:]
            hud.bar = [:]
            hud.update()
        case "face":
            hud.face = obj
            hud.bar = obj["bar"] as? Payload ?? [:]
            status?.button?.toolTip =
                obj["sharing"] as? Bool == true ? tr("SayHand · 持续传屏中", "SayHand · Streaming screen") : "SayHand"
            hud.update()
        case "voiceMeter":
            if hud.receivesVoice, hud.face["mic"] as? Bool == true, let db = data as? Int { hud.liveStrip.meter(db) }
        case "pressWords":
            if hud.receivesVoice, let id = obj["id"] as? Int,
               id == hud.press?["id"] as? Int, let words = obj["text"] as? String {
                hud.liveStrip.pressWords(id, words)
            }
        case "voiceWords":
            if hud.receivesVoice && hud.press == nil { hud.liveStrip.words(text) }
        case "voiceReceipt":
            if hud.receivesVoice && hud.press == nil { hud.liveStrip.acknowledge(text) }
        case "voiceClear": hud.liveStrip.clearWords()
        case "bar":
            // The GUI receives this bar atomically with Face. A separate
            // overlay event must not roll it back or trigger a second layout.
            if hud.gui { return }
            hud.bar = obj
            hud.update()
        case "hidden":
            hud.hidden = data as? Bool ?? false
            hud.update()
        case "trouble":
            hud.trouble = obj
            hud.update()
        case "done": hud.note(tr("完成", "Done"), 1.4)
        case "note": hud.note(text)
        case "cost": cost = text
        case "stop": hud.note(tr("已停止", "Stopped"), 1.5)
        case "pointerConfig":
            pointer.size = min(72, max(12, CGFloat(obj["size"] as? Double ?? 20)))
            pointer.rest = obj["rest"] as? Double ?? 4
        case "pointerTarget": hud.makeRoom(for: data as? [Int] ?? [])
        case "pointer": pointer.set(data as? [Int] ?? [])
        case "click": pointer.click()
        case "stay": pointer.stay = true
        case "leave": pointer.hide()
        default: break
        }
    }
    private func verifyPage() {
        guard smoke else { return }
        smoke = false
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
            Task { @MainActor in
                let success: Bool
                if self.pageReady, let page = self.settings.page {
                    success = await UITest.inspect(page)
                } else {
                    success = false
                }
                print(success ? "UI_TEST_OK" : "UI_TEST_FAILED")
                send("quit")
            }
        }
    }
}

@_cdecl("sh_run")
func runApp(_ gui: Bool) {
    _ = NSApplication.shared
    Desktop.shared.start(gui)
}
@_cdecl("sh_notify")
func notifyUI(_ action: UnsafePointer<CChar>, _ payload: UnsafePointer<CChar>) {
    let name = String(cString: action)
    let raw = Data(String(cString: payload).utf8)
    DispatchQueue.main.async {
        guard let value = try? JSONSerialization.jsonObject(with: raw, options: .fragmentsAllowed) else { return }
        Desktop.shared.receive(name, value)
    }
}
@_cdecl("sh_probe")
func nativeTest() -> Bool {
    let r = CGRect(x: -1780, y: -210, width: 1280, height: 720)
    guard desktopRect(desktopRect(r)) == r, !desktopScreens().isEmpty,
        toCore[55] == 0x5b, toCore[59] == 0xa2, toCore[100] == 0x77,
        Set(keyPairs.map { $0.1 }).count == keyPairs.count
    else { return false }
    var w: Float = 0
    var h: Float = 0
    "测试 Text".withCString { measureText($0, 16, 500, &w, &h) }
    return w > 0 && h > 0
}
