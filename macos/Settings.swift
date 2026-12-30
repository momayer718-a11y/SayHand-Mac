import AVFoundation
import AppKit
@preconcurrency import WebKit

// No remote web content. The page is part of the binary, with a restrictive
// CSP. Only small, typed commands sent by its main frame reach the Rust host.
final class Preferences: NSObject, NSWindowDelegate, WKScriptMessageHandler, WKNavigationDelegate {
    var window: NSWindow?
    var page: WKWebView?
    private var grab = false
    private var keyObserver: Any?
    private var didNavigate = false
    // A permission reply can arrive after leaving the microphone page.
    private var meterRequest = 0
    private let actions: Set<String> = [
        "practice", "permissions", "controls", "ready", "set", "reset", "connect", "login", "cancel", "cut",
        "balance", "paste", "open", "agent", "prefs", "forget", "hear", "grab", "finish", "close",
    ]
    func display(_ html: String) {
        if let window {
            window.makeKeyAndOrderFront(nil)
            return
        }
        let cfg = WKWebViewConfiguration()
        cfg.websiteDataStore = .nonPersistent()
        cfg.preferences.javaScriptCanOpenWindowsAutomatically = false
        cfg.userContentController.add(self, name: "sayhand")
        let web = WKWebView(frame: NSRect(x: 0, y: 0, width: 440, height: 672), configuration: cfg)
        web.navigationDelegate = self
        web.allowsBackForwardNavigationGestures = false
        let win = NSWindow(
            contentRect: web.frame, styleMask: [.titled, .closable, .miniaturizable], backing: .buffered,
            defer: false)
        win.isReleasedWhenClosed = false
        win.title = "SayHand"
        win.contentView = web
        win.delegate = self
        let accessory = NSTitlebarAccessoryViewController()
        accessory.layoutAttribute = .right
        let tools = NSView(frame: NSRect(x: 0, y: 0, width: 110, height: 26))
        let shortcuts = [
            ("play.circle", tr("离线演示", "Offline practice"), #selector(exercise)),
            ("slider.horizontal.3", tr("控制与费用", "Control & costs"), #selector(controls)),
            ("lock.shield", tr("系统权限", "System permissions"), #selector(access)),
        ]
        for (index, item) in shortcuts.enumerated() {
            guard let image = NSImage(systemSymbolName: item.0, accessibilityDescription: item.1) else { continue }
            let b = NSButton(image: image, target: self, action: item.2)
            b.frame = NSRect(x: CGFloat(index * 34), y: 1, width: 31, height: 24)
            b.bezelStyle = .accessoryBarAction
            b.isBordered = false
            b.toolTip = item.1
            tools.addSubview(b)
        }
        accessory.view = tools
        win.addTitlebarAccessoryViewController(accessory)
        win.center()
        window = win
        page = web
        didNavigate = false
        if let height = win.screen?.visibleFrame.height, height < win.frame.height + 16 {
            let scale = max(0.6, (height - 60) / 672)
            win.setContentSize(NSSize(width: 440 * scale, height: 672 * scale))
            web.pageZoom = scale
            win.center()
        }
        web.loadHTMLString(html, baseURL: nil)
        win.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        keyObserver = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged, .otherMouseDown]) {
            [weak self] event in
            guard let self, self.grab, event.window == self.window else { return event }
            let bits = modifierBits(CGEventFlags(rawValue: UInt64(event.modifierFlags.rawValue)))
            let key: Int32
            if event.type == .otherMouseDown {
                key = event.buttonNumber == 3 ? 5 : 6
            } else {
                key = toCore[event.keyCode] ?? 0
            }
            if event.type == .flagsChanged && bits.nonzeroBitCount < 2 && key != 0xa3 && key != 0xa5 { return nil }
            let mods: UInt32 = event.type == .flagsChanged && bits.nonzeroBitCount == 1 ? 0 : bits
            send("shortcut", jsonString(["key": Int(key), "mods": Int(mods)]))
            return nil
        }
    }
    @objc private func exercise() { Desktop.shared.showPractice() }
    @objc private func controls() { send("controls") }
    @objc private func access() { Desktop.shared.showAccess() }
    func setGrab(_ enabled: Bool) {
        grab = enabled
        grabbing(enabled)
    }
    func receive(_ value: Payload) {
        if value["say"] as? String == "key" && (value["key"] != nil || value["stop"] != nil) { setGrab(false) }
        page?.callAsyncJavaScript(
            "window.receive?.(payload)", arguments: ["payload": value], in: nil, in: .page, completionHandler: nil)
    }
    func windowWillClose(_ notification: Notification) {
        if let o = keyObserver {
            NSEvent.removeMonitor(o)
            keyObserver = nil
        }
        setGrab(false)
        meterRequest &+= 1
        page?.configuration.userContentController.removeScriptMessageHandler(forName: "sayhand")
        page?.navigationDelegate = nil
        page?.stopLoading()
        page = nil
        window = nil
        send("webClosed")
    }
    func webView(
        _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        let permitted =
            !didNavigate && action.targetFrame?.isMainFrame == true
            && action.request.url?.absoluteString == "about:blank"
        if permitted { didNavigate = true }
        decisionHandler(permitted ? .allow : .cancel)
    }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        window?.close()
        send("settings")
    }
    func userContentController(
        _ userContentController: WKUserContentController, didReceive message: WKScriptMessage
    ) {
        guard message.frameInfo.isMainFrame, message.webView === page,
            let body = message.body as? Payload, let name = body["do"] as? String, actions.contains(name)
        else { return }
        switch name {
        case "practice":
            exercise()
            return
        case "permissions":
            access()
            return
        case "controls":
            controls()
            return
        default: break
        }
        let data = jsonString(body)
        guard data.utf8.count < 131072 else { return }
        if name == "hear" { meterRequest &+= 1 }
        if name == "hear" && body["on"] as? Bool == true {
            let current = meterRequest
            if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
                AVCaptureDevice.requestAccess(for: .audio) { [weak self] ok in
                    DispatchQueue.main.async {
                        guard let self, self.window != nil, self.meterRequest == current else { return }
                        if ok { send("web", data) } else { Desktop.shared.showAccess() }
                    }
                }
                return
            } else if AVCaptureDevice.authorizationStatus(for: .audio) != .authorized {
                Desktop.shared.showAccess()
                return
            }
        }
        if name == "ready" { Desktop.shared.pageReady = true }
        send("web", data)
    }
}

final class AccessWindow: NSObject, NSWindowDelegate {
    var viewForInspection: NSView? { window?.contentView }
    private var window: NSWindow?
    private var buttons = [NSButton]()
    private let kinds = ["screen", "accessibility", "listen", "mic"]
    private var poll: Timer?
    func show() {
        if let w = window, w.isVisible {
            w.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            return
        }
        let w = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 480, height: 410), styleMask: [.titled, .closable],
            backing: .buffered, defer: false)
        w.delegate = self
        w.isReleasedWhenClosed = false
        w.title = tr("系统权限", "System Permissions")
        w.center()
        let v = w.contentView!
        func label(_ text: String, _ y: CGFloat, _ size: CGFloat, _ bold: Bool = false) {
            let l = NSTextField(wrappingLabelWithString: text)
            l.frame = NSRect(x: 24, y: y, width: 430, height: 48)
            l.font = .systemFont(ofSize: size, weight: bold ? .semibold : .regular)
            l.textColor = bold ? .labelColor : .secondaryLabelColor
            v.addSubview(l)
        }
        label(tr("让 SayHand 看见并操作这台 Mac", "Let SayHand see and control this Mac"), 342, 20, true)
        label(
            tr(
                "按需开启。任务截图、指令和语音会发送给你配置的模型服务商。随时可在系统设置撤销。",
                "Enable only what you need. Screenshots, requests and speech go to your configured model provider. Revoke access in System Settings."
            ), 299, 13)
        buttons = []
        let rows = [
            tr("屏幕录制 · 识别当前显示器", "Screen recording · see the active display"),
            tr("辅助功能 · 操作键盘和鼠标", "Accessibility · control mouse and keyboard"),
            tr("输入监控 · 热键、接管与急停", "Input monitoring · hotkeys and overrides"),
            tr("麦克风 · 按键或持续说话", "Microphone · hold to talk or hands-free"),
        ]
        for (i, title) in rows.enumerated() {
            let y = 254 - CGFloat(i) * 46
            let l = NSTextField(labelWithString: title)
            l.frame = NSRect(x: 24, y: y, width: 310, height: 23)
            v.addSubview(l)
            let b = NSButton(title: "", target: self, action: #selector(grant(_:)))
            b.bezelStyle = .rounded
            b.frame = NSRect(x: 337, y: y - 4, width: 118, height: 32)
            b.tag = i
            buttons.append(b)
            v.addSubview(b)
        }
        label(
            tr(
                "授权后点“重新检查”。若系统要求重启应用，请退出后再打开。",
                "Recheck access after granting permission. Relaunch the app if macOS asks you to."), 53, 12)
        let check = NSButton(title: tr("重新检查", "Recheck"), target: self, action: #selector(recheck))
        check.bezelStyle = .rounded
        check.frame = NSRect(x: 328, y: 16, width: 128, height: 34)
        v.addSubview(check)
        window = w
        refresh()
        poll?.invalidate()
        poll = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] t in
            if self?.window?.isVisible == true { self?.refresh() } else { t.invalidate() }
        }
        w.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
    func refresh() {
        let state = permissions()
        for b in buttons {
            let ok = state[kinds[b.tag]] as? Bool == true
            b.title = ok ? tr("已允许", "Allowed") : tr("前往授权", "Allow…")
            b.isEnabled = !ok
        }
    }
    func windowWillClose(_ n: Notification) {
        poll?.invalidate()
        poll = nil
        window = nil
        send("accessClosed")
    }
    @objc private func recheck() {
        refresh()
        let state = permissions()
        if ["screen", "post", "accessibility"].allSatisfy({ state[$0] as? Bool == true }) {
            window?.close()
            send("permissionsChanged")
        }
    }
    @objc private func grant(_ b: NSButton) {
        let kind = kinds[b.tag]
        switch kind {
        case "screen":
            if CGRequestScreenCaptureAccess() {
                refresh()
                return
            }
        case "listen":
            if CGRequestListenEventAccess() {
                refresh()
                return
            }
        case "accessibility":
            if AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary) {
                refresh()
                return
            }
        case "mic":
            if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
                AVCaptureDevice.requestAccess(for: .audio) { [weak self] _ in
                    DispatchQueue.main.async { self?.refresh() }
                }
                return
            }
        default: break
        }
        let suffix = ["ScreenCapture", "Accessibility", "ListenEvent", "Microphone"][b.tag]
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_" + suffix) {
            NSWorkspace.shared.open(url)
        }
    }
}
