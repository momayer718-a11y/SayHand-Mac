import AppKit

/// The sample document is entirely local. Its coordinate system matches the
/// Rust practice canvas. Only these views can be modified by a practice job.
private final class SampleDocument: NSView {
    override var isFlipped: Bool { true }
    var english = false
    var text = [UInt16]()
    var activeField = false, selected = false, moving = false, placed = false
    var point = CGPoint(x: 334, y: 286)
    var pointer: CGPoint?
    var keys = Set<Int32>()
    var highlighted = false
    let input = NSRect(x: 24, y: 45, width: 632, height: 60)
    let left = NSRect(x: 24, y: 157, width: 266, height: 102)
    let right = NSRect(x: 390, y: 157, width: 266, height: 102)
    var string: String { String(decoding: text, as: UTF16.self) }
    var correct: Bool {
        string == (english ? "Wednesday · Meeting at 10:00" : "周三 10:00 开会") && placed && !moving && keys.isEmpty
    }
    func reset() {
        text = []
        activeField = false
        selected = false
        moving = false
        placed = false
        keys = []
        pointer = nil
        highlighted = false
        needsDisplay = true
    }
    private func trp(_ zh: String, _ en: String) -> String { english ? en : zh }
    override func draw(_ dirtyRect: NSRect) {
        let blue = NSColor(srgbRed: 0.20, green: 0.37, blue: 0.86, alpha: 1)
        let ink = NSColor(srgbRed: 0.11, green: 0.15, blue: 0.25, alpha: 1)
        let label = NSColor(srgbRed: 0.33, green: 0.38, blue: 0.48, alpha: 1)
        func box(_ rect: NSRect, _ r: CGFloat, _ fill: NSColor, _ stroke: NSColor? = nil, _ dotted: Bool = false) {
            let path = NSBezierPath(roundedRect: rect, xRadius: r, yRadius: r)
            fill.setFill()
            path.fill()
            if let stroke {
                path.lineWidth = 1.5
                stroke.setStroke()
                if dotted { path.setLineDash([5, 5], count: 2, phase: 0) }
                path.stroke()
            }
        }
        func words(
            _ s: String, _ x: CGFloat, _ y: CGFloat, _ size: CGFloat, _ color: NSColor,
            _ weight: NSFont.Weight = .regular
        ) {
            (s as NSString).draw(
                at: NSPoint(x: x, y: y),
                withAttributes: [.font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: color])
        }
        box(bounds, 18, NSColor(srgbRed: 0.949, green: 0.96, blue: 0.986, alpha: 1))
        words(trp("日程标题", "Event title"), 25, 19, 13, label, .medium)
        box(input, 10, .white, activeField ? blue : NSColor(white: 0.84, alpha: 1))
        if string.isEmpty {
            words(trp("输入日程…", "Add an event…"), 42, 63, 18, .gray)
        } else {
            let width = (string as NSString).size(withAttributes: [
                .font: NSFont.systemFont(ofSize: 18, weight: .medium)
            ]).width
            if selected { box(NSRect(x: 39, y: 60, width: width + 6, height: 29), 3, blue) }
            words(string, 42, 63, 18, selected ? .white : ink, .medium)
            if activeField && !selected {
                blue.setFill()
                NSRect(x: 44 + width, y: 62, width: 1.5, height: 24).fill()
            }
        }
        words(trp("待安排", "Inbox"), 25, 127, 13, label, .semibold)
        words(trp("本周日程", "This week"), 391, 127, 13, label, .semibold)
        let line = NSColor(srgbRed: 0.66, green: 0.72, blue: 0.83, alpha: 1)
        box(left, 12, .clear, line, true)
        box(right, 12, .clear, line, true)
        words("→", 326, 187, 29, line, .medium)
        if !placed { words(trp("把卡片拖到这里", "Drop the card here"), right.minX + 67, 198, 14, label) }
        var card = placed ? right : left
        if moving { card.origin = CGPoint(x: point.x - 113, y: point.y - 56) }
        box(card, 12, .white, placed ? .systemGreen : line)
        box(NSRect(x: card.minX + 14, y: card.minY + 16, width: 5, height: 69), 2.5, placed ? .systemGreen : blue)
        words(trp("团队会议", "Team meeting"), card.minX + 32, card.minY + 23, 17, ink, .semibold)
        words(string.isEmpty ? trp("尚未填写", "Draft") : string, card.minX + 32, card.minY + 54, 13, label)
        words(trp("模拟文档只保留在这个窗口，关闭后清空。", "This sample is cleared when the window closes."), 25, 287, 13, label)
        if let p = pointer {
            let ring = NSBezierPath(ovalIn: NSRect(x: p.x - 11, y: p.y - 11, width: 22, height: 22))
            NSColor.white.setFill()
            ring.fill()
            blue.setStroke()
            ring.lineWidth = 1
            ring.stroke()
            let fill = NSBezierPath(ovalIn: NSRect(x: p.x - 8, y: p.y - 8, width: 16, height: 16))
            (highlighted ? NSColor.systemOrange : blue).setFill()
            fill.fill()
        }
    }
    func consume(_ event: Int32, _ x: Int32, _ y: Int32) -> Bool {
        let p = CGPoint(x: Int(x), y: Int(y))
        defer { needsDisplay = true }
        switch event {
        case 0:
            point = p
            if moving { pointer = p }
        case 1:
            point = p
            highlighted = true
            activeField = input.contains(p)
            if left.contains(p) && !placed { moving = true } else if !activeField { return false }
        case 2:
            if moving { placed = right.contains(p) }
            moving = false
            highlighted = false
        case 3:
            guard activeField, let unit = UInt16(exactly: x) else { return false }
            if selected {
                text = []
                selected = false
            }
            text.append(unit)
        case 4:
            guard activeField else { return false }
            keys.insert(x)
            if x == 65 && keys.contains(0x5b) { selected = true }
        case 5: keys.remove(x)
        case 6: return false
        case 7: pointer = p
        case 8: highlighted = true
        default: return false
        }
        return true
    }
}

private final class Exercise: NSObject, NSWindowDelegate {
    static let shared = Exercise()
    let doc = SampleDocument(frame: NSRect(x: 30, y: 91, width: 680, height: 330))
    private let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 740, height: 544), styleMask: [.titled, .closable, .miniaturizable],
        backing: .buffered, defer: false)
    private let status = NSTextField(labelWithString: "")
    private let button = NSButton()
    private var verify = false, success = false, checkedStop = false
    private var id: UInt64 = 0
    private var monitor: Any?
    private var monday = false, changed = false
    private var english = false
    private func msg(_ zh: String, _ en: String) -> String { english ? en : zh }
    func run(_ automate: Bool, _ en: Bool) -> Bool {
        verify = automate
        english = en
        doc.english = en
        NSApp.setActivationPolicy(automate ? .prohibited : .accessory)
        window.title = msg("SayHand  ·  离线演示", "SayHand  ·  Offline practice")
        window.isReleasedWhenClosed = false
        window.delegate = self
        let v = window.contentView!
        func label(_ text: String, _ y: CGFloat, _ h: CGFloat, _ size: CGFloat, _ bold: Bool) {
            let a = NSTextField(wrappingLabelWithString: text)
            a.frame = NSRect(x: 30, y: y, width: 680, height: h)
            a.font = .systemFont(ofSize: size, weight: bold ? .semibold : .regular)
            a.textColor = bold ? .labelColor : .secondaryLabelColor
            v.addSubview(a)
        }
        label(msg("试一试中途改口", "Change a request mid-task"), 484, 34, 24, true)
        label(
            msg(
                "固定脚本只操作下方的模拟文档，不录音、不采集屏幕、不联网。演示中点按任意位置即可接管。",
                "Only the sample below changes. No microphone, screen capture or network. Click to take over."),
            429, 44, 14, false)
        v.addSubview(doc)
        status.frame = NSRect(x: 30, y: 30, width: 522, height: 29)
        status.font = .systemFont(ofSize: 15, weight: .medium)
        status.stringValue = msg("从“周一开会”改到周三，再安排进本周日程。", "Move a Monday meeting to Wednesday, then schedule it.")
        v.addSubview(status)
        button.frame = NSRect(x: 564, y: 23, width: 154, height: 42)
        button.bezelStyle = .rounded
        button.title = msg("开始演示", "Start")
        button.keyEquivalent = "\r"
        button.target = self
        button.action = #selector(start)
        v.addSubview(button)
        if automate {
            DispatchQueue.main.async { self.start() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 15) { self.finish(false) }
        } else {
            window.center()
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
            monitor = NSEvent.addLocalMonitorForEvents(matching: [
                .leftMouseDown, .rightMouseDown, .scrollWheel, .keyDown,
            ]) { [weak self] event in
                guard let self, self.id != 0 else { return event }
                self.stop()
                return nil
            }
        }
        NSApp.run()
        if let monitor { NSEvent.removeMonitor(monitor) }
        return !automate || success
    }
    @objc private func start() {
        if id != 0 {
            stop()
            return
        }
        doc.reset()
        monday = false
        changed = false
        button.title = msg("停止", "Stop")
        id = sh_practice_begin(english, verify)
        if id == 0 {
            finish(false)
            return
        }
        if verify && !checkedStop {
            let previous = id
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) {
                self.stop()
                self.checkedStop = !self.event(previous, 3, 65, 0) && self.doc.string.isEmpty
                if self.checkedStop { self.start() } else { self.finish(false) }
            }
        }
    }
    private func stop() {
        sh_practice_cancel()
        id = 0
        doc.pointer = nil
        doc.keys = []
        doc.moving = false
        doc.highlighted = false
        doc.needsDisplay = true
        status.stringValue = msg("已接管。后续动作已取消。", "You have control. Remaining actions were cancelled.")
        button.title = msg("再试一次", "Try again")
    }
    func windowWillClose(_ notification: Notification) {
        sh_practice_cancel()
        finish(true)
    }
    private func finish(_ ok: Bool) {
        success = ok
        NSApp.stop(nil)
        if let ev = NSEvent.otherEvent(
            with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
            context: nil, subtype: 0, data1: 0, data2: 0)
        {
            NSApp.postEvent(ev, atStart: true)
        }
    }
    func event(_ token: UInt64, _ kind: Int32, _ x: Int32, _ y: Int32) -> Bool {
        guard token == id, id != 0 else { return false }
        switch kind {
        case 9:
            if x == 3 && !monday { monday = doc.string == (english ? "Monday · Meeting at 10:00" : "周一 10:00 开会") }
            if x == 4 { changed = doc.string == (english ? "Wednesday · Meeting at 10:00" : "周三 10:00 开会") }
            let lines = [
                msg("点按标题栏", "Focus the title"), msg("输入周一的会议", "Type the Monday meeting"),
                msg("改口了，换成周三", "Change the date to Wednesday"), msg("拖入本周日程", "Drag it into this week"),
            ]
            guard (1...4).contains(x) else { return false }
            status.stringValue = "\(x) / 4    " + lines[Int(x) - 1]
        case 10, 11:
            let ok = kind == 10 && monday && changed && doc.correct
            doc.pointer = nil
            doc.needsDisplay = true
            status.stringValue =
                ok
                ? msg("完成。周三 10:00 的会议已排入本周。", "Done. Wednesday’s 10:00 meeting is scheduled.")
                : msg("演示已中断，请重试。", "Practice was interrupted. Try again.")
            button.title = msg("再演示一次", "Replay")
            id = 0
            if verify {
                print(
                    "PRACTICE stop=\(checkedStop) initial=\(monday) revised=\(changed) dropped=\(doc.placed) released=\(doc.keys.isEmpty && !doc.moving) pass=\(ok)"
                )
                if UITest.path != nil { _ = UITest.snapshot(window.contentView, "practice") }
                finish(ok && checkedStop)
            }
        default: return doc.consume(kind, x, y)
        }
        return true
    }
}

@_cdecl("sh_practice_run")
func runPractice(_ verify: Bool, _ english: Bool) -> Bool {
    _ = NSApplication.shared
    return Exercise.shared.run(verify, english)
}
@_cdecl("sh_practice_event")
func practiceEvent(_ id: UInt64, _ kind: Int32, _ x: Int32, _ y: Int32) -> Bool {
    mainSync { Exercise.shared.event(id, kind, x, y) }
}
