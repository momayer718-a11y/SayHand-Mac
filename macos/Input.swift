import AppKit
import ApplicationServices
import Carbon.HIToolbox
import CoreGraphics

// The shared engine uses virtual-key names. Keep that protocol private to the
// bridge; keyboard events actually posted to macOS use ANSI hardware keycodes.
let keyPairs: [(Int32, CGKeyCode)] = [
    (0x41, 0), (0x53, 1), (0x44, 2), (0x46, 3), (0x48, 4), (0x47, 5), (0x5a, 6), (0x58, 7), (0x43, 8), (0x56, 9),
    (0x42, 11), (0x51, 12), (0x57, 13), (0x45, 14), (0x52, 15), (0x59, 16), (0x54, 17), (0x31, 18), (0x32, 19),
    (0x33, 20), (0x34, 21), (0x36, 22), (0x35, 23), (0xbb, 24), (0x39, 25), (0x37, 26), (0xbd, 27), (0x38, 28),
    (0x30, 29), (0xdd, 30), (0x4f, 31), (0x55, 32), (0xdb, 33), (0x49, 34), (0x50, 35), (0x0d, 36), (0x4c, 37),
    (0x4a, 38), (0xde, 39), (0x4b, 40), (0xba, 41), (0xdc, 42), (0xbc, 43), (0xbf, 44), (0x4e, 45), (0x4d, 46),
    (0xbe, 47), (9, 48), (0x20, 49), (0xc0, 50), (8, 51), (27, 53), (0x5c, 54), (0x5b, 55), (0xa0, 56),
    (0xa4, 58), (0xa2, 59), (0xa1, 60), (0xa5, 61), (0xa3, 62), (0x24, 115), (0x21, 116), (0x2e, 117),
    (0x23, 119), (0x22, 121), (0x25, 123), (0x27, 124), (0x28, 125), (0x26, 126), (0x2d, 114),
    (112, 122), (113, 120), (114, 99), (115, 118), (116, 96), (117, 97), (118, 98), (119, 100), (120, 101),
    (121, 109), (122, 103), (123, 111), (124, 105), (125, 107), (126, 113), (127, 106), (128, 64), (129, 79),
    (130, 80), (131, 90),
]
private let toMac = Dictionary(uniqueKeysWithValues: keyPairs + [(0x10, 56), (0x11, 59), (0x12, 58)])
let toCore = Dictionary(uniqueKeysWithValues: keyPairs.map { ($0.1, $0.0) })
let masks: [CGEventFlags] = [.maskControl, .maskAlternate, .maskShift, .maskCommand]
func modifierBits(_ f: CGEventFlags) -> UInt32 {
    var bits: UInt32 = 0
    for (i, m) in masks.enumerated() where f.contains(m) { bits |= 1 << i }
    return bits
}
private func eventFlags(_ m: UInt32) -> CGEventFlags {
    var f = CGEventFlags()
    for (i, mask) in masks.enumerated() where m & (1 << i) != 0 { f.insert(mask) }
    return f
}
private let ownTag = Int64.random(in: 1...Int64.max - 1)
private let inputLock = NSLock()
private var healthy = false
private var usingRightOption = false
// NX_DEVICELALTKEYMASK and NX_DEVICERALTKEYMASK, from IOLLEvent.h.
// The aggregate Option bit stays set if both sides are pressed.
private let leftOptionSide: UInt64 = 0x20
private let rightOptionSide: UInt64 = 0x40
func optionDown(_ code: CGKeyCode, flags: CGEventFlags) -> Bool {
    let sides = flags.rawValue & (leftOptionSide | rightOptionSide)
    if sides == 0 { return flags.contains(.maskAlternate) }
    return sides & (code == 61 ? rightOptionSide : leftOptionSide) != 0
}

// Only a swallowed, right-only press belongs to SayHand. Never let a
// second physical modifier disappear from the executor's safety check.
func inputModifiers(_ flags: CGEventFlags, talking: Bool, left: Bool, right: Bool) -> UInt32 {
    let mask = modifierBits(flags)
    guard talking, right, !left, flags.rawValue & leftOptionSide == 0 else { return mask }
    return mask & ~UInt32(2)
}
private var keyCapture = false
private var tapPort: CFMachPort?
private var hookLoop: CFRunLoop?
private var hookThread: Thread?
private var lastPosted: CGPoint?
private var panels = [String: CGRect]()
func protectPanel(_ name: String, _ frame: CGRect?) {
    let rect = frame.map(desktopRect)
    locked { panels[name] = rect }
}
private func isControl(_ p: CGPoint) -> Bool { locked { panels.values.contains { $0.contains(p) } } }
private func locked<T>(_ f: () -> T) -> T {
    inputLock.lock()
    defer { inputLock.unlock() }
    return f()
}
func grabbing(_ on: Bool) { locked { keyCapture = on } }
private func tagAndPost(_ e: CGEvent, flags: CGEventFlags, relay: Bool = false) {
    e.flags = flags
    e.setIntegerValueField(.eventSourceUserData, value: relay ? ownTag + 1 : ownTag)
    e.post(tap: .cghidEventTap)
}
@_cdecl("sh_ready")
func inputReady() -> Bool {
    guard locked({ healthy }), hasScreen(), CGPreflightPostEventAccess(), CGPreflightScreenCaptureAccess(),
        !IsSecureEventInputEnabled()
    else { return false }
    return safeForeground()
}
@_cdecl("sh_cursor")
func readCursor(_ x: UnsafeMutablePointer<Int32>, _ y: UnsafeMutablePointer<Int32>) -> UInt32 {
    let point = CGEvent(source: nil)?.location ?? .zero
    x.pointee = Int32(point.x)
    y.pointee = Int32(point.y)
    let flags = CGEventSource.flagsState(.combinedSessionState)
    let talking = locked { usingRightOption } && flags.contains(.maskAlternate)
    var mask = inputModifiers(
        flags, talking: talking,
        left: talking && CGEventSource.keyState(.hidSystemState, key: 58),
        right: talking && CGEventSource.keyState(.hidSystemState, key: 61))
    for (i, b) in [CGMouseButton.left, .right, .center].enumerated()
    where CGEventSource.buttonState(.combinedSessionState, button: b) { mask |= 16 << i }
    return mask
}
@_cdecl("sh_idle")
func idleTime() -> Double {
    watched.map { CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: $0) }.min() ?? 0
}
@_cdecl("sh_warp")
func warpBack(_ x: Int32, _ y: Int32) {
    let p = CGPoint(x: Int(x), y: Int(y))
    CGWarpMouseCursorPosition(p)
    locked { lastPosted = nil }
}
func unicodePair(
    _ chars: [UniChar], _ source: CGEventSource?, allow: () -> Bool = { true },
    _ deliver: (CGEvent) -> Void
) -> Bool {
    guard let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
        let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
    else { return false }
    for e in [down, up] {
        e.keyboardSetUnicodeString(stringLength: chars.count, unicodeString: chars)
        // Event construction can be delayed by system load. Recheck the task
        // immediately before the press. The release must always follow it.
        if e.type == .keyDown && !allow() { return false }
        deliver(e)
    }
    return true
}
@_cdecl("sh_post")
func postInput(_ kind: Int32, _ x: Int32, _ y: Int32, _ mods: UInt32, _ generation: UInt64, _ focus: UInt64) -> Bool
{
    let releasing = (kind == 1 && y < 0) || (kind == 2 && y == 0)
    // Returning the pointer is a movement too. Never pull it across a
    // foreground change, even when the held button has already been released.
    // Check the window after event construction, just before the native post.
    func currentTarget() -> Bool {
        focus != 0 && focus >> 32 != UInt64(getpid())
            && frontWindow()["id"] as? UInt64 == focus && sh_authorized(generation)
    }
    if !releasing && kind != 5 {
        guard inputReady(), sh_authorized(generation) else { return false }
        // A keyboard operation always needs a window. The Finder desktop
        // without any open windows may still be targeted by pointer actions.
        let typing = kind == 2 || kind == 3
        if typing && focus & 0xffff_ffff == 0 { return false }
    }
    let flags = eventFlags(mods)
    let source = CGEventSource(stateID: .privateState)
    source?.localEventsSuppressionInterval = 0
    switch kind {
    case 0:
        let point = CGPoint(x: Int(x), y: Int(y))
        let type: CGEventType =
            mods & 16 != 0
            ? .leftMouseDragged
            : mods & 32 != 0 ? .rightMouseDragged : mods & 64 != 0 ? .otherMouseDragged : .mouseMoved
        let button: CGMouseButton = mods & 32 != 0 ? .right : mods & 64 != 0 ? .center : .left
        guard
            let e = CGEvent(
                mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button)
        else { return false }
        guard currentTarget() else { return false }
        locked { lastPosted = point }
        tagAndPost(e, flags: flags)
    case 1:
        let buttons: [CGMouseButton] = [.left, .right, .center]
        let types: [CGEventType] =
            y > 0
            ? [.leftMouseDown, .rightMouseDown, .otherMouseDown] : [.leftMouseUp, .rightMouseUp, .otherMouseUp]
        guard (0...2).contains(x), let point = locked({ lastPosted }) ?? CGEvent(source: nil)?.location,
            let e = CGEvent(
                mouseEventSource: source, mouseType: types[Int(x)], mouseCursorPosition: point,
                mouseButton: buttons[Int(x)])
        else { return false }
        if !releasing && (isControl(point) || !currentTarget()) { return false }
        e.setIntegerValueField(.mouseEventClickState, value: Int64(abs(y)))
        tagAndPost(e, flags: flags)
    case 2, 5:
        guard let key = toMac[x], let e = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: y != 0)
        else { return false }
        guard releasing || kind == 5 || currentTarget() else { return false }
        tagAndPost(e, flags: kind == 5 ? CGEventSource.flagsState(.hidSystemState) : flags, relay: kind == 5)
    case 3:
        let chars: [UniChar] = y == 0 ? [UniChar(x)] : [UniChar(x), UniChar(y)]
        return unicodePair(chars, source, allow: currentTarget) { tagAndPost($0, flags: []) }
    case 4:
        guard
            let e = CGEvent(
                scrollWheelEvent2Source: source, units: .line, wheelCount: 1, wheel1: x, wheel2: 0, wheel3: 0)
        else { return false }
        if let p = locked({ lastPosted }) { e.location = p }
        if isControl(e.location) || !currentTarget() { return false }
        tagAndPost(e, flags: flags)
    default: return false
    }
    return true
}
private let watched: [CGEventType] = [
    .keyDown, .keyUp, .flagsChanged, .mouseMoved, .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp,
    .otherMouseDown, .otherMouseUp, .scrollWheel, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged,
]
private func intercept(
    _ proxy: CGEventTapProxy, _ type: CGEventType, _ event: CGEvent, _ context: UnsafeMutableRawPointer?
) -> Unmanaged<CGEvent>? {
    let pass = Unmanaged.passUnretained(event)
    if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
        locked { healthy = false; usingRightOption = false }
        send("invalidated")
        DispatchQueue.main.async { send("attention", "输入监听已暂停，请检查权限并重新启动会话。Input monitoring paused.") }
        return pass
    }
    let tag = event.getIntegerValueField(.eventSourceUserData)
    if tag == ownTag + 1 { return pass }
    let ours: Int32 = tag == ownTag ? 10 : 0
    let p = event.location
    let mods = Int32(modifierBits(event.flags))
    let consume: Bool
    switch type {
    case .keyDown, .keyUp, .flagsChanged:
        let k = CGKeyCode(truncatingIfNeeded: event.getIntegerValueField(.keyboardEventKeycode))
        let vk = toCore[k] ?? 0
        var down = type == .keyDown
        if type == .flagsChanged {
            guard vk != 0 else { return pass }
            // Polling the current keyboard for a past edge loses fast presses
            // when AppKit is busy. Use the flags carried by the event itself.
            down = (k == 61 || k == 58) ? optionDown(k, flags: event.flags)
                : CGEventSource.keyState(.hidSystemState, key: k)
        }
        if ours == 0 && locked({ keyCapture }) {
            if down && (mods.nonzeroBitCount > 1 || type != .flagsChanged || vk == 0xa3 || vk == 0xa5) {
                DispatchQueue.main.async {
                    send(
                        "shortcut",
                        jsonString([
                            "key": vk, "mods": type == .flagsChanged && mods.nonzeroBitCount == 1 ? 0 : mods,
                        ]))
                }
            }
            return nil
        }
        consume = sh_event(ours, vk, down ? 1 : 0, mods, 0, 0, 0, 0)
        if ours == 0 && k == 61 { locked { usingRightOption = consume && down } }
    case .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged:
        if ours != 0 { return pass }
        let dx = Int32(clamping: event.getIntegerValueField(.mouseEventDeltaX))
        let dy = Int32(clamping: event.getIntegerValueField(.mouseEventDeltaY))
        consume = sh_event(1, 0, 0, mods, Int32(p.x), Int32(p.y), dx, dy)
        if !consume { locked { lastPosted = nil } }
    default:
        if ours != 0 { return pass }
        if isControl(p) && type != .scrollWheel { return pass }
        let b = Int32(clamping: event.getIntegerValueField(.mouseEventButtonNumber))
        let down = type == .leftMouseDown || type == .rightMouseDown || type == .otherMouseDown
        if locked({ keyCapture }) && b >= 3 && down {
            DispatchQueue.main.async { send("shortcut", jsonString(["key": b == 3 ? 5 : 6, "mods": 0])) }
            return nil
        }
        consume = sh_event(type == .scrollWheel ? 3 : 2, b, down ? 1 : 0, mods, Int32(p.x), Int32(p.y), 0, 0)
    }
    return consume ? nil : pass
}
@_cdecl("sh_watch")
func watchInput(_ enabled: Bool) -> Bool {
    if !enabled {
        let (port, loop) = locked { () -> (CFMachPort?, CFRunLoop?) in
            let old = (tapPort, hookLoop)
            healthy = false
            usingRightOption = false
            tapPort = nil
            hookLoop = nil
            lastPosted = nil
            return old
        }
        if let port { CFMachPortInvalidate(port) }
        if let loop { CFRunLoopStop(loop) }
        return true
    }
    guard AXIsProcessTrusted() && CGPreflightPostEventAccess() else { return false }
    let ready = DispatchSemaphore(value: 0)
    let thread = Thread {
        let mask = watched.reduce(UInt64(0)) { $0 | (1 << $1.rawValue) }
        guard
            let port = CGEvent.tapCreate(
                tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap, eventsOfInterest: mask,
                callback: intercept, userInfo: nil),
            let source = CFMachPortCreateRunLoopSource(nil, port, 0)
        else {
            ready.signal()
            return
        }
        let loop = CFRunLoopGetCurrent()!
        CFRunLoopAddSource(loop, source, .commonModes)
        CGEvent.tapEnable(tap: port, enable: true)
        locked {
            tapPort = port
            hookLoop = loop
            healthy = true
        }
        ready.signal()
        CFRunLoopRun()
        CFRunLoopRemoveSource(loop, source, .commonModes)
    }
    thread.name = "SayHand input"
    thread.qualityOfService = .userInteractive
    hookThread = thread
    thread.start()
    ready.wait()
    return locked { healthy }
}
