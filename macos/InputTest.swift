import AppKit
import CoreGraphics

// The verification process owns no document windows. The PID-specific tap is
// installed on this thread only. It drops the test events after decoding them.
private var observed = [UInt16]()
private var releases = 0
private struct MouseRecord: Equatable {
    let kind: UInt32
    let x: Int, y: Int, value: Int64
    init(_ e: CGEvent) {
        kind = e.type.rawValue
        x = Int(e.location.x)
        y = Int(e.location.y)
        value = e.getIntegerValueField(e.type == .scrollWheel ? .scrollWheelEventDeltaAxis1 : .mouseEventClickState)
    }
}
private var received = [MouseRecord]()
private let specimen: Int64 = Int64.random(in: 1...Int64.max)
private func receiveLocal(
    _ proxy: CGEventTapProxy, _ type: CGEventType, _ event: CGEvent,
    _ context: UnsafeMutableRawPointer?
) -> Unmanaged<CGEvent>? {
    guard event.getIntegerValueField(.eventSourceUserData) == specimen else {
        return Unmanaged.passUnretained(event)
    }
    if type == .keyDown {
        var count = 0
        var units = [UniChar](repeating: 0, count: 16)
        event.keyboardGetUnicodeString(
            maxStringLength: units.count, actualStringLength: &count, unicodeString: &units)
        observed.append(contentsOf: units.prefix(count))
    } else if type == .keyUp {
        releases += 1
    } else {
        received.append(MouseRecord(event))
    }
    return nil
}
@_cdecl("sh_test_input")
func inputDiagnostic() -> Bool {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.prohibited)
    let expected = "Mac 中文 e\u{0301} 🖐🏽"
    guard let port = SHCreateSelfTap(receiveLocal),
        let source = CFMachPortCreateRunLoopSource(nil, port, 0)
    else {
        print("PID event tap unavailable. Check Accessibility and Input Monitoring.")
        return false
    }
    let loop = CFRunLoopGetCurrent()!
    CFRunLoopAddSource(loop, source, .defaultMode)
    defer {
        CFRunLoopRemoveSource(loop, source, .defaultMode)
        CFMachPortInvalidate(port)
    }
    CGEvent.tapEnable(tap: port, enable: true)
    for scalar in expected.unicodeScalars {
        let units = Array(String(scalar).utf16)
        guard
            unicodePair(
                units, CGEventSource(stateID: .privateState),
                { event in
                    event.flags = []
                    event.setIntegerValueField(.eventSourceUserData, value: specimen)
                    SHPostSelf(event)
                })
        else { return false }
    }
    let end = ProcessInfo.processInfo.systemUptime + 3
    while ProcessInfo.processInfo.systemUptime < end && releases < expected.unicodeScalars.count {
        CFRunLoopRunInMode(.defaultMode, 0.02, true)
    }
    let valid = observed == Array(expected.utf16) && releases == expected.unicodeScalars.count
    print(
        "INPUT_TEST self_pid=\(getpid()) units=\(observed.count)/\(expected.utf16.count) releases=\(releases)/\(expected.unicodeScalars.count) exact=\(valid)"
    )
    guard valid else { return false }
    var expectedMouse = [MouseRecord]()
    let input = CGEventSource(stateID: .privateState)
    input?.localEventsSuppressionInterval = 0
    func mouse(_ event: CGEvent?, _ count: Int64 = 1) -> Bool {
        guard let event else { return false }
        event.flags = []
        if event.type != .scrollWheel { event.setIntegerValueField(.mouseEventClickState, value: count) }
        event.setIntegerValueField(.eventSourceUserData, value: specimen)
        expectedMouse.append(MouseRecord(event))
        SHPostSelf(event)
        return true
    }
    func flush() -> Bool {
        let end = ProcessInfo.processInfo.systemUptime + 2
        while received.count < expectedMouse.count && ProcessInfo.processInfo.systemUptime < end {
            CFRunLoopRunInMode(.defaultMode, 0.005, true)
        }
        return received == expectedMouse
    }
    for (id, b) in desktopScreens() {
        for i in 0..<25 {
            let x = b.minX + (b.width * CGFloat(2 * (i % 5) + 1) / 10).rounded()
            let y = b.minY + (b.height * CGFloat(2 * (i / 5) + 1) / 10).rounded()
            let at = CGPoint(x: x, y: y)
            for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
                guard
                    mouse(
                        CGEvent(
                            mouseEventSource: input, mouseType: kind, mouseCursorPosition: at, mouseButton: .left))
                else { return false }
            }
            if i % 5 == 4 && !flush() {
                print("Mouse coordinates changed in transit")
                return false
            }
        }
        let start = CGPoint(x: b.midX.rounded(), y: b.midY.rounded())
        for kind in [CGEventType.rightMouseDown, .rightMouseUp] {
            guard
                mouse(
                    CGEvent(
                        mouseEventSource: input, mouseType: kind, mouseCursorPosition: start, mouseButton: .right))
            else { return false }
        }
        for count: Int64 in [1, 2] {
            for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
                guard
                    mouse(
                        CGEvent(
                            mouseEventSource: input, mouseType: kind, mouseCursorPosition: start, mouseButton: .left
                        ), count)
                else { return false }
            }
        }
        for (i, kind) in [CGEventType.leftMouseDown, .leftMouseDragged, .leftMouseDragged, .leftMouseUp]
            .enumerated()
        {
            let point = CGPoint(x: start.x + CGFloat(i * 12), y: start.y + CGFloat(i * 15))
            guard
                mouse(
                    CGEvent(
                        mouseEventSource: input, mouseType: kind, mouseCursorPosition: point, mouseButton: .left)),
                flush()
            else { return false }
        }
        for amount: Int32 in [-3, 3] {
            let scroll = CGEvent(
                scrollWheelEvent2Source: input, units: .line, wheelCount: 1, wheel1: amount, wheel2: 0, wheel3: 0)
            scroll?.location = start
            guard mouse(scroll), flush() else { return false }
        }
        print("POINTER_TEST display=\(id) self_pid_only grid=25/25 secondary=1 double=1 drag=1 wheel=2")
    }
    print("POINTER_TEST delivery=\(received.count)/\(expectedMouse.count) exact=\(received==expectedMouse)")
    return !received.isEmpty && received == expectedMouse
}
