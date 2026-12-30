import AppKit
@preconcurrency import CoreMedia
import CoreVideo
import ScreenCaptureKit

// No global clicks or desktop content are used here. Each SCK allowlist has
// exactly one non-activating, mouse-transparent panel owned by this process.
private final class Grid: NSView {
    override var isFlipped: Bool { true }
    var second = false
    var targets: [CGPoint] {
        var items = [CGPoint]()
        for row in 0..<5 {
            let y = (bounds.height * CGFloat(2 * row + 1) / 10).rounded()
            for column in 0..<5 {
                let x = (bounds.width * CGFloat(2 * column + 1) / 10).rounded()
                items.append(CGPoint(x: x, y: y))
            }
        }
        return items
    }
    override func draw(_ rect: CGRect) {
        NSColor.clear.setFill()
        rect.fill(using: .copy)
        NSColor(calibratedWhite: 0.45, alpha: 0.65).setFill()
        NSRect(x: 0, y: 0, width: bounds.width, height: 3).fill()
        for p in targets {
            NSColor.black.setFill()
            NSBezierPath(ovalIn: CGRect(x: p.x - 10, y: p.y - 10, width: 20, height: 20)).fill()
            (second ? NSColor.systemRed : NSColor(srgbRed: 0.05, green: 1, blue: 0.14, alpha: 1)).setFill()
            NSBezierPath(rect: CGRect(x: p.x - 6, y: p.y - 6, width: 12, height: 12)).fill()
        }
    }
}
private enum CalibrationError: Error {
    case noPermission, missingWindow, missingDisplay, invalidBuffer, missingTargets, timeout
}

// The window server can still be scaling a newly ordered panel while
// NSWindow.frame already reports its final rectangle. Check two successive
// geometry snapshots before measuring. Never retry a failed measurement.
private func gridFilter(_ id: CGDirectDisplayID, _ b: CGRect, _ windowID: CGWindowID) async throws -> SCContentFilter {
    let end = ProcessInfo.processInfo.systemUptime + 2
    var aligned = false
    while ProcessInfo.processInfo.systemUptime < end {
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        guard let screen = content.displays.first(where: { $0.displayID == id }),
            CGDisplayBounds(id) == b
        else { throw CalibrationError.missingDisplay }
        if let own = content.windows.first(where: {
            $0.windowID == windowID && $0.owningApplication?.processID == getpid()
        }), own.frame == b {
            if aligned { return SCContentFilter(display: screen, including: [own]) }
            aligned = true
        } else {
            aligned = false
        }
        try await Task.sleep(nanoseconds: 35_000_000)
    }
    throw CalibrationError.timeout
}
// The sample and its locked pixel buffer stay on the capture executor.
// Only the measured points cross back to AppKit for window conversion.
private func measureGrid(
    _ id: CGDirectDisplayID, _ b: CGRect, _ windowID: CGWindowID, _ targets: [CGPoint]
) async throws -> (Int, [(CGPoint, CGPoint)]) {
    let filter = try await gridFilter(id, b, windowID)
    let cfg = screenConfiguration(b, 15)
    let shot = try await SCScreenshotManager.captureSampleBuffer(contentFilter: filter, configuration: cfg)
    guard let buf = shot.imageBuffer, CVPixelBufferGetWidth(buf) == Int(b.width),
        CVPixelBufferGetHeight(buf) == Int(b.height),
        CVPixelBufferGetPixelFormatType(buf) == kCVPixelFormatType_32BGRA,
        CVPixelBufferLockBaseAddress(buf, .readOnly) == kCVReturnSuccess
    else { throw CalibrationError.invalidBuffer }
    defer { CVPixelBufferUnlockBaseAddress(buf, .readOnly) }
    guard let p = CVPixelBufferGetBaseAddress(buf)?.assumingMemoryBound(to: UInt8.self) else {
        throw CalibrationError.invalidBuffer
    }
    let stride = CVPixelBufferGetBytesPerRow(buf)
    var results = [(CGPoint, CGPoint)]()
    for target in targets {
        var n = 0
        var sumX = 0
        var sumY = 0
        let px = Int(target.x)
        let py = Int(target.y)
        for y in max(0, py - 12)..<min(Int(b.height), py + 12) {
            for x in max(0, px - 12)..<min(Int(b.width), px + 12) {
                let off = y * stride + 4 * x
                if p[off + 1] > 175 && p[off] < 125 && p[off + 2] < 125 {
                    n += 1
                    sumX += x
                    sumY += y
                }
            }
        }
        guard n >= 50 else { continue }
        let actual = CGPoint(x: b.minX + Double(sumX) / Double(n) + 0.5, y: b.minY + Double(sumY) / Double(n) + 0.5)
        results.append((target, actual))
    }
    return (stride, results)
}
@MainActor
private func calibrate(_ id: CGDirectDisplayID, _ b: CGRect) async throws {
    let panel = NSPanel(
        contentRect: desktopRect(b), styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false
    )
    panel.animationBehavior = .none
    panel.isOpaque = false
    panel.backgroundColor = .clear
    panel.ignoresMouseEvents = true
    panel.hasShadow = false
    panel.level = .floating
    panel.hidesOnDeactivate = false
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
    let grid = Grid(frame: CGRect(origin: .zero, size: b.size))
    panel.contentView = grid
    panel.setFrame(desktopRect(b), display: true)
    panel.orderFrontRegardless()
    defer { panel.orderOut(nil) }
    panel.display()
    panel.displayIfNeeded()
    CATransaction.flush()
    var stride = 0
    var maxError: Double = 0
    var good = 25
    for sample in 1...3 {
        let (pitch, measured) = try await measureGrid(id, b, CGWindowID(panel.windowNumber), grid.targets)
        stride = pitch
        var hits = 0
        var worst = 0.0
        for (target, actual) in measured {
            let local = grid.convert(
                panel.convertPoint(
                    fromScreen: CGPoint(x: actual.x, y: CGDisplayBounds(CGMainDisplayID()).height - actual.y)),
                from: nil)
            let error = hypot(local.x - target.x, local.y - target.y)
            if error <= 1.0 { hits += 1 }
            worst = max(worst, error)
        }
        print("GRID_SAMPLE display=\(id) sample=\(sample) points=\(hits)/25 error=\(worst)")
        maxError = max(maxError, worst)
        good = min(good, hits)
    }
    print(
        "CALIBRATE display=\(id) bounds=\(b) backing=\(panel.backingScaleFactor) hits=\(good)/25 maxErrorPt=\(maxError) stride=\(stride)"
    )
    guard good == 25 else { throw CalibrationError.missingTargets }
    let t = await privateGridStream(CGWindowID(panel.windowNumber), b)
    guard t > 0 else { throw CalibrationError.missingWindow }
    defer {
        screenStop(t)
        sh_grid_end(t)
    }
    for second in [false, true] {
        grid.second = second
        grid.needsDisplay = true
        panel.display()
        var count: Int32 = 0
        let end = ProcessInfo.processInfo.systemUptime + 3
        while ProcessInfo.processInfo.systemUptime < end {
            count = sh_grid_hits(t, second)
            if count == 25 && hasScreen() { break }
            try await Task.sleep(nanoseconds: 50_000_000)
        }
        print("STREAM display=\(id) refreshed=\(second) hits=\(count)/25 ready=\(hasScreen())")
        guard count == 25, hasScreen() else { throw CalibrationError.missingTargets }
    }
}
@_cdecl("sh_calibrate")
func calibration() -> Bool {
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.prohibited)
    guard CGPreflightScreenCaptureAccess() else {
        print("Screen Recording permission required")
        return false
    }
    let screens = desktopScreens()
    guard !screens.isEmpty else { return false }
    var ok = false
    Task { @MainActor in
        do {
            for (id, b) in screens { try await calibrate(id, b) }
            ok = true
        } catch { print("Calibration error: \(error)") }
        NSApp.stop(nil)
        if let event = NSEvent.otherEvent(
            with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
            context: nil, subtype: 0, data1: 0, data2: 0)
        {
            NSApp.postEvent(event, atStart: true)
        }
    }
    NSApp.run()
    return ok
}
