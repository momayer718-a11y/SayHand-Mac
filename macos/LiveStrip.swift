import AppKit

/// The two rows have independent lifetimes. Input samples only repaint the
/// waveform. Changing the job or the display never resets the speech receipt.
private final class InputWave: NSView {
    static let mint = NSColor(srgbRed: 0.36, green: 0.94, blue: 0.76, alpha: 1)
    private var values = [CGFloat](repeating: 0, count: 8)

    func push(_ db: Int) {
        let level = min(1, max(0, CGFloat(db + 50) / 32))
        if level == 0 && !values.contains(where: { $0 > 0 }) { return }
        values.removeFirst()
        values.append(level)
        needsDisplay = true
    }

    func reset() {
        values = Array(repeating: 0, count: values.count)
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        for (i, level) in values.enumerated() {
            let height = 3 + round(level * 14)
            let bar = CGRect(x: CGFloat(i) * 4, y: floor((bounds.height - height) / 2), width: 2.5, height: height)
            Self.mint.withAlphaComponent(0.46 + 0.54 * min(1, level * 2)).setFill()
            NSBezierPath(roundedRect: bar, xRadius: 1.25, yRadius: 1.25).fill()
        }
    }
}

final class LiveStrip: NSView {
    private let wave = InputWave(frame: NSRect(x: 0, y: 25, width: 32, height: 20))
    private let voice = NSTextField(labelWithString: "")
    private let caption = NSTextField(labelWithString: "")
    private let job = NSTextField(labelWithString: "")
    private let display = NSTextField(labelWithString: "")
    private let badge = NSTextField(labelWithString: "")
    private let icon = NSImageView(frame: NSRect(x: 0, y: 3, width: 14, height: 14))
    private var expires: Timer?
    private var lastWords: TimeInterval?
    private var lastLoud: TimeInterval?
    private var receipt = ""
    private var recent = ""
    private var press: Payload?
    private var pressID: Int? { press?["id"] as? Int }
    private var symbol = ""
    private var stage = ""
    private var stripWidth: CGFloat {
        if press != nil { return chineseUI ? 354 : 414 }
        return chineseUI ? 302 : 382
    }
    private lazy var sizeRule = widthAnchor.constraint(equalToConstant: stripWidth)
    private var stageBegan: TimeInterval = 0
    private var clock: Timer?
    private var jobName: String?
    private var jobTitle = ""
    private var noise: Double = -55
    private var active = false
    private var showText: Bool { UITest.enabled || !UserDefaults.standard.bool(forKey: "SayHand.hideLiveText") }

    init() {
        super.init(frame: NSRect(x: 0, y: 0, width: 302, height: 46))
        sizeRule.isActive = true
        heightAnchor.constraint(equalToConstant: frame.height).isActive = true
        addSubview(wave)
        addSubview(icon)
        for field in [voice, caption, job, display, badge] {
            field.usesSingleLineMode = true
            field.lineBreakMode = .byTruncatingTail
            field.font = .systemFont(ofSize: 12, weight: .medium)
            field.textColor = .white
            addSubview(field)
        }
        voice.font = .systemFont(ofSize: 12, weight: .semibold)
        badge.font = .systemFont(ofSize: 11, weight: .semibold)
        badge.alignment = .center
        badge.wantsLayer = true
        badge.layer?.cornerRadius = 6
        caption.font = .systemFont(ofSize: 13, weight: .medium)
        caption.lineBreakMode = .byTruncatingHead
        display.font = .systemFont(ofSize: 11, weight: .medium)
        display.alignment = .right
        display.textColor = NSColor.white.withAlphaComponent(0.68)
        icon.contentTintColor = NSColor(srgbRed: 0.56, green: 0.72, blue: 1, alpha: 1)
        job.textColor = NSColor.white.withAlphaComponent(0.89)
        setAccessibilityLabel(tr("实时语音和任务状态", "Live speech and task"))
        renderVoice()
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    private var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
    func meter(_ db: Int) {
        wave.push(db)
        let time = now
        // Estimate the room floor. Amplitude alone never counts as recognition.
        let sample = Double(min(-22, max(-70, db)))
        noise += (sample - noise) * (sample < noise ? 0.16 : 0.018)
        if Double(db) > max(-45, noise + 8) { lastLoud = time }
        let isActive = lastLoud.map { time - $0 < 0.32 } ?? false
        if isActive != active {
            active = isActive
            renderVoice()
        }
    }

    func words(_ text: String) {
        recent = showText ? text : ""
        lastWords = now
        receipt = "heard"
        expires?.invalidate()
        let timer = Timer(timeInterval: 4.5, repeats: false) { [weak self] _ in self?.clearWords() }
        expires = timer
        RunLoop.main.add(timer, forMode: .common)
        renderVoice()
    }

    func pressWords(_ id: Int, _ text: String) {
        guard pressID == id else { return }
        recent = showText ? text : ""
        lastWords = now
        renderVoice()
    }

    private func updatePress(_ next: Payload?) {
        guard next != nil || press != nil else { return }
        let changed = pressID != next?["id"] as? Int
        press = next
        if changed {
            active = false
            lastLoud = nil
            wave.reset()
            clearWords()
        }
        renderVoice()
    }

    func acknowledge(_ state: String) {
        guard lastWords != nil, state != receipt else { return }
        receipt = state
        renderVoice()
    }

    func clearWords() {
        expires?.invalidate()
        expires = nil
        recent = ""
        receipt = ""
        lastWords = nil
        renderVoice()
    }

    func reset() {
        press = nil
        active = false
        lastLoud = nil
        noise = -55
        wave.reset()
        clearWords()
    }

    private func renderVoice() {
        if let press { return renderPress(press) }
        wave.isHidden = false
        let value: String
        let received: String
        switch receipt {
        case "heard": received = tr("已听到", "Heard")
        case "accepted": received = tr("已接收", "Received")
        case "sent": received = tr("已提交", "Submitted")
        case "background": received = tr("非指令", "Background")
        default: received = ""
        }
        if !recent.isEmpty { value = recent }
        else if lastWords != nil { value = tr("已识别语音", "Speech recognized") }
        else if active { value = tr("正在识别…", "Transcribing…") }
        else { value = tr("可以直接说下一句", "Keep speaking anytime") }
        drawLine(active ? tr("正在听", "Listening") : tr("可说话", "Mic on"),
                 value, received, dim: !active, muted: receipt == "background")
    }

    private func renderPress(_ state: Payload) {
        let phase = state["phase"] as? String ?? "ready"
        let n = state["queued"] as? Int ?? 0
        let key = state["key"] as? String ?? tr("右 Option", "Right Option")
        let automatic = state["by_hand"] as? Bool == true
        let recognized = lastWords != nil
        let words = recent.isEmpty ? tr("已识别语音", "Speech recognized") : recent
        let next = tr("按住 \(key) 继续说", "Hold \(key) to speak again")
        wave.isHidden = phase != "holding"
        switch phase {
        case "opening":
            drawLine(tr("准备中", "Starting"), tr("正在打开麦克风…", "Opening microphone…"), "")
        case "holding":
            let hint = active ? tr("正在识别…", "Transcribing…") : tr("请说话…", "Speak now…")
            let tag = automatic ? tr("停顿后提交", "Auto submit") : tr("松开执行", "Release to run")
            drawLine(tr("正在听", "Listening"), recognized ? words : hint, tag)
        case "finalizing":
            drawLine(tr("转写中", "Finishing"), recognized ? words : tr("正在核对最后几个字…", "Finishing transcript…"),
                     tr("已松开", "Released"))
        case "queued":
            drawLine(tr("已接收", "Received"), recognized ? words : next, tr("待执行 \(n)", "\(n) queued"))
        case "submitted":
            drawLine(tr("已提交", "Submitted"), recognized ? words : next, tr("按键接着说", "Hold for next"))
        default:
            drawLine(tr("待命", "Ready"), next, "", dim: true)
        }
    }

    private func drawLine(_ label: String, _ value: String, _ received: String, dim: Bool = false, muted: Bool = false) {
        voice.textColor = dim ? InputWave.mint.withAlphaComponent(0.84) : InputWave.mint
        voice.stringValue = label
        // AppKit's intrinsic width may already reflect the previous label's
        // truncation. Reserve room for the text cell's insets on both sides.
        let labelWidth = ceil((label as NSString).size(withAttributes: [.font: voice.font!]).width) + 10
        voice.frame = NSRect(x: wave.isHidden ? 0 : 37, y: 25, width: labelWidth, height: 19)
        badge.stringValue = received
        badge.isHidden = received.isEmpty
        let tagWidth: CGFloat = received.isEmpty ? 0 :
            ceil((received as NSString).size(withAttributes: [.font: badge.font!]).width) + 14
        badge.frame = NSRect(x: stripWidth - tagWidth, y: 26, width: tagWidth, height: 18)
        badge.textColor = muted ? .lightGray : InputWave.mint
        let ink = badge.textColor ?? .white
        badge.layer?.backgroundColor = ink.withAlphaComponent(0.12).cgColor
        let leading = voice.frame.maxX + 4
        let right = received.isEmpty ? 0 : tagWidth + 7
        caption.frame = NSRect(x: leading, y: 25, width: max(0, stripWidth - leading - right), height: 20)
        caption.stringValue = value
        caption.textColor = NSColor.white.withAlphaComponent(lastWords != nil ? 0.98 : 0.73)
    }

    func pauseClock() {
        clock?.invalidate()
        clock = nil
        stage = ""
    }

    private func renderJob() {
        let seconds = Int(now - stageBegan)
        let busy = clock != nil && seconds >= 2
        var title = jobTitle
        if busy && seconds >= 4 && ["locate", "plan", "detail", "check"].contains(stage) {
            title = tr("等待模型响应", "Waiting for model")
        }
        if busy { title += tr(" · \(seconds) 秒", " · \(seconds)s") }
        if let n = press?["queued"] as? Int, n > 0, press?["phase"] as? String != "queued" {
            title += tr(" · 待执行 \(n)", " · \(n) queued")
        }
        if let name = jobName, !name.isEmpty { title += " · " + name }
        if job.stringValue != title {
            job.stringValue = title
            job.toolTip = title
        }
    }

    func work(_ face: Payload, bar: Payload, note: String) {
        updatePress(face["press"] as? Payload)
        if sizeRule.constant != stripWidth {
            sizeRule.constant = stripWidth
            renderVoice()
        }
        let key = face["stage"] as? String ?? "idle"
        let stop = bar["stop"] as? Bool == true
        let number = face["display_number"] as? Int ?? 0
        let phase = press?["phase"] as? String ?? ""
        let showName = face["named"] as? Bool == true && !["holding", "finalizing"].contains(phase)
        let name = showName ? bar["text"] as? String : nil
        var (image, title) = Self.descriptionForWork(key)
        if face["paused"] as? Bool == true {
            (image, title) = Self.descriptionForWork("control")
        } else if key == "idle" && !stop && phase == "holding" {
            (image, title) = ("text.bubble", press?["by_hand"] as? Bool == true
                ? tr("说完后停顿即可提交", "Pause to submit")
                : tr("松开前只显示字幕", "Preview until you release the key"))
        } else if key == "idle" && !stop && phase == "finalizing" {
            (image, title) = ("text.bubble", tr("可以按住发言键说下一条", "Hold the key for your next command"))
        } else if !note.isEmpty && !stop {
            (image, title) = ("info.circle", note)
        } else if key == "idle" && stop {
            (image, title) = ("ellipsis.circle", tr("等待下一步", "Waiting for next step"))
        }
        jobTitle = title
        jobName = name
        let whereText = number > 0 ? tr("屏幕 \(number)", "Display \(number)") : ""
        if symbol != image {
            symbol = image
            icon.image = NSImage(systemSymbolName: image, accessibilityDescription: nil)
        }
        if stage != key {
            pauseClock()
            stage = key
            stageBegan = now
            if ["locate", "plan", "detail", "check", "wait", "update", "frame", "switch"].contains(key) {
                let tick = Timer(timeInterval: 1, repeats: true) { [weak self] _ in self?.renderJob() }
                clock = tick
                RunLoop.main.add(tick, forMode: .common)
            }
            icon.contentTintColor = key == "control" || key == "retry" ? .systemOrange :
                NSColor(srgbRed: 0.56, green: 0.72, blue: 1, alpha: 1)
        }
        if display.stringValue != whereText { display.stringValue = whereText }
        let width = whereText.isEmpty ? 0 : ceil(display.intrinsicContentSize.width) + 4
        display.frame = NSRect(x: stripWidth - width, y: 0, width: width, height: 18)
        job.frame = NSRect(x: 19, y: 0, width: stripWidth - 24 - width, height: 19)
        renderJob()
    }

    private static func descriptionForWork(_ stage: String) -> (String, String) {
        switch stage {
        case "control": return ("hand.raised", tr("你正在操作，任务已暂停", "You have control · Task paused"))
        case "switch": return ("display.2", tr("切换屏幕", "Switching displays"))
        case "frame": return ("display", tr("等待新画面", "Waiting for the screen"))
        case "mark": return ("pencil.tip", tr("标注中", "Annotating"))
        case "scroll": return ("arrow.up.arrow.down", tr("正在滚动", "Scrolling"))
        case "type": return ("keyboard", tr("正在输入", "Typing"))
        case "launch": return ("macwindow", tr("正在打开应用", "Opening app"))
        case "wait": return ("hourglass", tr("等待画面更新", "Waiting for screen update"))
        case "click": return ("cursorarrow.click", tr("正在点击", "Clicking"))
        case "move": return ("cursorarrow", tr("移动指针", "Moving pointer"))
        case "check": return ("checkmark.circle", tr("核对操作结果", "Checking result"))
        case "act": return ("play.circle", tr("执行操作", "Running action"))
        case "update": return ("arrow.triangle.2.circlepath", tr("接入新指令", "Updating instructions"))
        case "detail": return ("plus.magnifyingglass", tr("放大查看细节", "Inspecting details"))
        case "locate": return ("scope", tr("正在定位目标", "Finding target"))
        case "user": return ("person.crop.circle", tr("等你继续", "Waiting for you"))
        case "plan": return ("ellipsis.circle", tr("分析指令", "Understanding request"))
        case "retry": return ("arrow.clockwise", tr("准备重试", "Retrying"))
        default: return ("checkmark.circle", tr("就绪", "Ready"))
        }
    }

    // Native fixture assertions inspect the labels the user actually sees.
    var visibleText: [String] { [voice, caption, job, display, badge].map(\.stringValue) }
    var statusFits: Bool {
        [voice, badge].allSatisfy { field in
            guard !field.isHidden, !field.stringValue.isEmpty else { return true }
            let size = field.cell?.cellSize.width ?? 0
            return size > 0 && field.bounds.width >= ceil(size) + 2
        } && !voice.frame.intersects(caption.frame) && !caption.frame.intersects(badge.frame)
    }
}
