import AppKit

var chineseUI = Locale.preferredLanguages.first?.hasPrefix("zh") ?? false
func tr(_ zh: String, _ en: String) -> String { chineseUI ? zh : en }

private func hudPanel(_ passive: Bool) -> NSPanel {
    let window = NSPanel(
        contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    // The tip and the hit regions use Quartz points from the very first frame.
    window.animationBehavior = .none
    window.isOpaque = false
    window.backgroundColor = .clear
    window.isFloatingPanel = true
    window.hasShadow = !passive
    window.hidesOnDeactivate = false
    window.ignoresMouseEvents = passive
    window.level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + (passive ? 3 : 2))
    window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
    return window
}

final class Dot: NSView {
    var pressed = false
    override func draw(_ dirtyRect: NSRect) {
        let outer = bounds.insetBy(dx: 1, dy: 1)
        NSColor.white.setFill()
        NSBezierPath(ovalIn: outer).fill()
        let r = outer.insetBy(dx: 2, dy: 2)
        let g = NSGradient(colors: [
            NSColor(srgbRed: 0.45, green: 0.87, blue: 1, alpha: 1),
            NSColor(srgbRed: 0.22, green: 0.37, blue: 0.97, alpha: 1),
            NSColor(srgbRed: 0.42, green: 0.20, blue: 0.85, alpha: 1),
        ])
        g?.draw(in: NSBezierPath(ovalIn: r), angle: 50)
        let s: CGFloat = pressed ? 0.48 : 0.25
        NSColor.white.setFill()
        NSBezierPath(ovalIn: r.insetBy(dx: r.width * s, dy: r.height * s)).fill()
    }
}
final class PointerPanel {
    private let win = hudPanel(true), dot = Dot()
    var size: CGFloat = 20, rest: Double = 4, stay = false
    private var timer: Timer?
    init() { win.contentView = dot }
    func set(_ pt: [Int]) {
        guard pt.count == 2 else { return }
        let r = CGRect(x: CGFloat(pt[0]) - size / 2, y: CGFloat(pt[1]) - size / 2, width: size, height: size)
        win.setFrame(desktopRect(r), display: true)
        if !win.isVisible { win.orderFrontRegardless() }
        timer?.invalidate()
        if !stay {
            timer = Timer.scheduledTimer(withTimeInterval: rest, repeats: false) { [weak self] _ in
                if self?.stay == false { self?.hide() }
            }
        }
    }
    func hide() {
        stay = false
        win.orderOut(nil)
        timer?.invalidate()
    }
    func click() {
        dot.pressed = true
        dot.needsDisplay = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.16) { [weak self] in
            self?.dot.pressed = false
            self?.dot.needsDisplay = true
        }
    }
}

private final class BubbleButton: NSButton {
    override func rightMouseDown(with event: NSEvent) { Desktop.shared.popup() }
    override func mouseDown(with event: NSEvent) {
        guard let host = window else { return }
        let origin = host.frame.origin
        let start = NSEvent.mouseLocation
        var moving = false
        while let next = host.nextEvent(matching: [.leftMouseDragged, .leftMouseUp]) {
            if next.type == .leftMouseUp { break }
            let now = NSEvent.mouseLocation
            let dx = now.x - start.x
            let dy = now.y - start.y
            if !moving && hypot(dx, dy) < 4 { continue }
            moving = true
            host.setFrameOrigin(CGPoint(x: origin.x + dx, y: origin.y + dy))
            protectPanel("hud", host.frame)
        }
        if moving { Desktop.shared.hud.rememberPosition() } else { performClick(nil) }
    }
}
private final class EditorPanel: NSPanel { override var canBecomeKey: Bool { true } }
final class HUD: NSObject, NSTextFieldDelegate {
    private let win = hudPanel(false)
    var viewForInspection: NSView? { win.contentView }
    let liveStrip = LiveStrip()
    private struct LiveLayout: Equatable {
        let screen: [Int]?
        let stop, sharing, zh, press: Bool
    }
    private var liveLayout: LiveLayout?
    private var wasLive = false
    var hideLiveText: Bool { UserDefaults.standard.bool(forKey: "SayHand.hideLiveText") }
    func toggleLiveText() {
        UserDefaults.standard.set(!hideLiveText, forKey: "SayHand.hideLiveText")
        liveStrip.clearWords()
    }
    var press: Payload? { face["press"] as? Payload }
    var receivesVoice: Bool { !off && (press != nil || (face["mic"] as? Bool == true && face["live"] as? Bool == true)) }
    private var editor: EditorPanel?
    private var previous: NSRunningApplication?
    private var ttl: Timer?
    var gui = false, hidden = false, working = false, off = true
    var bar: Payload = [:], face: Payload = [:], trouble: Payload = [:]
    private var tip = ""
    private let orb: NSImage? = Bundle.main.url(forResource: "ball", withExtension: "png").flatMap {
        NSImage(contentsOf: $0)
    }
    func note(_ text: String, _ seconds: Double = 3.5) {
        tip = text
        ttl?.invalidate()
        ttl = Timer.scheduledTimer(withTimeInterval: seconds, repeats: false) { [weak self] _ in
            self?.tip = ""
            self?.update()
        }
        update()
    }
    private let positionKey = "SayHand.bubble.position.v1"
    // The capture excludes this app, but the real window still intercepts
    // input. Temporarily move one row away from a covered destination. Never
    // move a consent dialog or save the temporary position as a user choice.
    func makeRoom(for point: [Int]) {
        guard point.count == 2, liveLayout?.stop == true, win.isVisible,
              face["question"] == nil || face["question"] is NSNull,
              trouble["error"] == nil, let area = win.screen?.visibleFrame,
              UITest.enabled || NSEvent.pressedMouseButtons == 0 else { return }
        let old = win.frame
        let target = desktopRect(CGRect(x: point[0], y: point[1], width: 1, height: 1))
        guard old.insetBy(dx: -6, dy: -6).intersects(target) else { return }
        let distance = old.height + 18
        let direction: CGFloat = old.midY > area.midY ? -1 : 1
        let next = old.offsetBy(dx: 0, dy: distance * direction)
        guard area.contains(next), !next.intersects(target) else { return }
        protectPanel("hudMove", old)
        protectPanel("hud", next)
        win.setFrameOrigin(next.origin)
        protectPanel("hudMove", nil)
    }
    func rememberPosition() {
        guard let screen = win.screen else { return }
        let v = screen.visibleFrame
        let x = (win.frame.midX - v.minX) / v.width
        let y = (win.frame.midY - v.minY) / v.height
        liveLayout = nil
        UserDefaults.standard.set([x, y], forKey: positionKey)
        update()
    }
    func resetPosition() {
        liveLayout = nil
        UserDefaults.standard.removeObject(forKey: positionKey)
        update()
    }
    func update() {
        let question = face["question"] as? String
        let stop = bar["stop"] as? Bool == true
        let mic = face["mic"] as? Bool == true
        let listening = face["hears"] as? Bool == true
        let error = trouble["error"] as? String
        if wasLive && !receivesVoice { liveStrip.reset() }
        wasLive = receivesVoice
        let dual = receivesVoice && question == nil && error == nil
        if !dual { liveStrip.pauseClock() }
        var title = bar["text"] as? String ?? ""
        if face["lost"] as? Bool == true { title = tr("重新连接中…", "Reconnecting…") }
        if mic && title.isEmpty { title = listening ? tr("正在听", "Listening") : tr("麦克风已打开", "Mic on") }
        if face["paused"] as? Bool == true { title = tr("你正在操作", "You have control") }
        if !tip.isEmpty && !stop { title = tip }
        if let error { title = error }
        if let question { title = question }
        if (off && gui) || (!gui && bar.isEmpty && tip.isEmpty)
            || (hidden && !stop && !mic && press == nil && question == nil && error == nil)
        {
            liveLayout = nil
            protectPanel("hud", nil)
            win.orderOut(nil)
            return
        }
        let screenBounds = (bar["screen"] as? [Int]) ?? (face["place"] as? [Any])?.first as? [Int]
        var layout: LiveLayout?
        if dual {
            liveStrip.work(face, bar: bar, note: tip)
            layout = LiveLayout(screen: screenBounds, stop: stop, sharing: face["sharing"] as? Bool == true, zh: chineseUI, press: press != nil)
            if layout == liveLayout && win.isVisible { return }
        }
        liveLayout = nil
        var screen = NSScreen.screens.first
        if let a = screenBounds, a.count == 4 {
            let target = desktopRect(CGRect(x: a[0], y: a[1], width: a[2], height: a[3]))
            func area(_ s: NSScreen) -> CGFloat {
                let visible = s.frame.intersection(target)
                return visible.isNull ? 0 : visible.width * visible.height
            }
            screen = NSScreen.screens.max { area($0) < area($1) }
        }
        guard let screen else { return }
        let stack = NSStackView()
        stack.orientation = .horizontal
        stack.spacing = 8
        stack.alignment = .centerY
        let orbButton = BubbleButton(title: "", target: self, action: #selector(typeNow))
        orbButton.isBordered = false
        orbButton.imageScaling = .scaleProportionallyUpOrDown
        orbButton.image =
            orb ?? NSImage(systemSymbolName: "waveform.circle.fill", accessibilityDescription: "SayHand")
        orbButton.toolTip = tr("点按输入，拖动调整位置，右键打开菜单", "Click to type, drag to move, secondary click for menu")
        orbButton.setAccessibilityLabel(tr("输入指令", "Type a command"))
        orbButton.contentTintColor = .white
        orbButton.widthAnchor.constraint(equalToConstant: 32).isActive = true
        orbButton.heightAnchor.constraint(equalToConstant: 32).isActive = true
        stack.addArrangedSubview(orbButton)
        if face["sharing"] as? Bool == true {
            let live = NSTextField(labelWithString: tr("传屏中", "Sharing"))
            live.font = .systemFont(ofSize: 11, weight: .bold)
            live.textColor = .systemOrange
            stack.addArrangedSubview(live)
        }
        if dual {
            liveStrip.removeFromSuperview()
            stack.addArrangedSubview(liveStrip)
        } else if mic {
            let led = NSImageView(
                image: NSImage(
                    systemSymbolName: listening ? "waveform" : "mic.fill", accessibilityDescription: "Mic")!)
            led.contentTintColor = .systemOrange
            stack.addArrangedSubview(led)
        }
        if !dual && !title.isEmpty {
            let text = NSTextField(wrappingLabelWithString: title)
            text.font = .systemFont(ofSize: 13, weight: .medium)
            text.textColor = .white
            text.maximumNumberOfLines = question == nil ? 2 : 0
            text.lineBreakMode = question == nil ? .byTruncatingTail : .byWordWrapping
            text.toolTip = (trouble["detail"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? title
            let width = min(370, ceil((title as NSString).size(withAttributes: [.font: text.font!]).width) + 5)
            text.preferredMaxLayoutWidth = width
            text.widthAnchor.constraint(equalToConstant: width).isActive = true
            stack.addArrangedSubview(text)
        }
        func action(_ label: String, _ command: String, _ color: NSColor) {
            let b = NSButton(title: label, target: self, action: #selector(button(_:)))
            b.identifier = NSUserInterfaceItemIdentifier(command)
            if command == "stop" || command == "pause" {
                let hint = command == "stop" ? tr("停止当前任务", "Stop task") : tr("暂停语音会话", "Pause voice session")
                b.toolTip = hint
                b.setAccessibilityLabel(hint)
            }
            b.isBordered = false
            b.font = .systemFont(ofSize: 12, weight: .semibold)
            b.contentTintColor = .white
            b.wantsLayer = true
            b.layer?.backgroundColor = color.cgColor
            b.layer?.cornerRadius = 12
            b.attributedTitle = NSAttributedString(
                string: label, attributes: [.foregroundColor: NSColor.white, .font: b.font!])
            b.heightAnchor.constraint(equalToConstant: 25).isActive = true
            b.widthAnchor.constraint(equalToConstant: dual ? 28 : max(26, b.intrinsicContentSize.width + 16)).isActive = true
            stack.addArrangedSubview(b)
        }
        if question != nil {
            action(tr("取消", "Cancel"), "no", .darkGray)
            action(tr("确认", "Confirm"), "yes", .systemBlue)
        } else if error != nil {
            action(trouble["button"] as? String ?? tr("重试", "Retry"), "retry", .systemBlue)
        } else if stop {
            action("■", "stop", .systemRed)
        } else if mic && face["live"] as? Bool == true {
            action("Ⅱ", "pause", .darkGray)
        }
        let padding: CGFloat = stack.arrangedSubviews.count == 1 ? 5 : 10
        let content = NSView()
        content.wantsLayer = true
        content.layer?.backgroundColor = NSColor(srgbRed: 0.095, green: 0.105, blue: 0.145, alpha: 0.96).cgColor
        content.layer?.borderWidth = 0.7
        content.layer?.borderColor = NSColor.white.withAlphaComponent(0.24).cgColor
        content.layer?.cornerRadius = 21
        stack.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(stack)
        let size = stack.fittingSize
        let width = max(42, size.width + 2 * padding)
        let height = max(42, size.height + 10)
        let v = screen.visibleFrame
        var r = NSRect(x: round(v.midX - width / 2), y: v.maxY - height - 10, width: width, height: height)
        if !UITest.enabled, let anchor = UserDefaults.standard.array(forKey: positionKey) as? [CGFloat],
            anchor.count == 2
        {
            r.origin.x = round(max(v.minX + 6, min(v.maxX - width - 6, v.minX + anchor[0] * v.width - width / 2)))
            r.origin.y = round(
                max(v.minY + 6, min(v.maxY - height - 6, v.minY + anchor[1] * v.height - height / 2)))
        }
        protectPanel("hud", r)
        win.setFrame(r, display: false)
        win.contentView = content
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: content.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: content.centerYAnchor),
        ])
        win.orderFrontRegardless()
        win.invalidateShadow()
        liveLayout = layout
    }
    @objc private func button(_ b: NSButton) {
        guard let name = b.identifier?.rawValue else { return }
        if name == "retry" && !working && !AXIsProcessTrusted() {
            Desktop.shared.showAccess()
            return
        }
        send(name)
    }
    @objc func typeNow() {
        if !gui { return }
        if !working {
            send("settings")
            return
        }
        if let editor {
            editor.makeKeyAndOrderFront(nil)
            return
        }
        previous = NSWorkspace.shared.frontmostApplication
        send("typing", "1")
        let r = win.frame
        let e = EditorPanel(
            contentRect: NSRect(x: r.midX - 240, y: r.minY - 62, width: 480, height: 54),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        e.level = .popUpMenu
        e.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        e.hidesOnDeactivate = false
        e.backgroundColor = .clear
        e.isOpaque = false
        e.hasShadow = true
        let bg = NSVisualEffectView(frame: e.contentView!.bounds)
        bg.material = .popover
        bg.state = .active
        bg.wantsLayer = true
        bg.layer?.cornerRadius = 17
        bg.layer?.masksToBounds = true
        e.contentView = bg
        let field = NSTextField(frame: NSRect(x: 17, y: 14, width: 444, height: 24))
        field.placeholderString = tr("输入指令，回车执行，Esc 取消", "Type a request. Return to submit, Esc to cancel.")
        field.isBezeled = false
        field.drawsBackground = false
        field.font = .systemFont(ofSize: 16)
        field.delegate = self
        field.target = self
        field.action = #selector(submit(_:))
        bg.addSubview(field)
        editor = e
        protectPanel("editor", e.frame)
        e.makeKeyAndOrderFront(nil)
        e.makeFirstResponder(field)
        NotificationCenter.default.addObserver(
            self, selector: #selector(cancel), name: NSWindow.didResignKeyNotification, object: e)
    }
    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        if selector == #selector(NSResponder.cancelOperation(_:)) {
            cancel()
            return true
        }
        return false
    }
    @objc func cancel() {
        guard let editor else { return }
        NotificationCenter.default.removeObserver(self, name: NSWindow.didResignKeyNotification, object: editor)
        self.editor = nil
        editor.orderOut(nil)
        protectPanel("editor", nil)
        send("typing", "0")
    }
    @objc func submit(_ field: NSTextField) {
        let text = field.stringValue
        cancel()
        let expected = previous?.processIdentifier
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
            guard let pid = expected, pid != getpid(),
                NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
            else {
                self.note(tr("前台应用已切换，请重新输入", "The target app changed. Please try again."))
                return
            }
            send("typed", text)
        }
    }
}
