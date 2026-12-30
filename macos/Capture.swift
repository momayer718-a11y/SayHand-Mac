import AppKit
@preconcurrency import CoreMedia
import CoreVideo
import ScreenCaptureKit

// Rust works in Quartz global points. Request exactly one BGRA pixel per point
// from ScreenCaptureKit, including when the backing surface is Retina.
func screenConfiguration(_ frame: CGRect, _ fps: Int) -> SCStreamConfiguration {
    let cfg = SCStreamConfiguration()
    cfg.width = Int(frame.width)
    cfg.height = Int(frame.height)
    cfg.pixelFormat = kCVPixelFormatType_32BGRA
    cfg.showsCursor = false
    cfg.capturesAudio = false
    cfg.queueDepth = 3
    cfg.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(fps))
    return cfg
}
private let screenLock = NSLock()
private var active: DisplayCapture?
private var validFrame = false
private func withScreen<T>(_ f: () -> T) -> T {
    screenLock.lock()
    defer { screenLock.unlock() }
    return f()
}
func hasScreen() -> Bool {
    withScreen {
        guard let current = active, validFrame else { return false }
        return ProcessInfo.processInfo.systemUptime - current.lastSignal <= 2.5
    }
}
func invalidateScreen() {
    let old = withScreen { () -> DisplayCapture? in
        let previous = active
        active = nil
        validFrame = false
        return previous
    }
    old?.stop()
}
private final class DisplayCapture: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    let token: UInt64, frame: CGRect, fps: Int
    let frames = DispatchQueue(label: "app.sayhand.capture", qos: .userInitiated)
    var stream: SCStream?
    var lastSignal: TimeInterval = 0  // protected by screenLock
    var fallback = false  // accessed on frames only
    let privateWindow: CGWindowID?
    init(_ t: UInt64, _ f: CGRect, _ rate: Int, only: CGWindowID? = nil) {
        token = t
        frame = f
        fps = rate
        privateWindow = only
    }
    func fail(_ message: String) {
        guard
            withScreen({
                if active !== self { return false }
                validFrame = false
                active = nil
                return true
            })
        else { return }
        stop()
        message.withCString { sh_screen_error(token, $0) }
    }
    func stop() {
        let old = withScreen { () -> SCStream? in
            let old = stream
            stream = nil
            return old
        }
        old?.stopCapture(completionHandler: nil)
    }
    func start() async {
        guard CGPreflightScreenCaptureAccess() else {
            fail("请在系统设置允许屏幕录制，再重新开始。Screen Recording permission required.")
            return
        }
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            guard let screen = content.displays.first(where: { CGDisplayBounds($0.displayID) == frame }) else {
                fail("显示器布局已改变，请重新开始。Display layout changed.")
                return
            }
            let own = content.applications.filter { $0.processID == getpid() }
            let filter: SCContentFilter
            if let id = privateWindow {
                guard
                    let w = content.windows.first(where: {
                        $0.owningApplication?.processID == getpid() && $0.windowID == id
                    })
                else {
                    fail("Calibration requires an owned window.")
                    return
                }
                filter = SCContentFilter(display: screen, including: [w])
            } else {
                guard !own.isEmpty else {
                    fail("无法排除应用窗口，已停止。Unable to exclude SayHand windows.")
                    return
                }
                filter = SCContentFilter(display: screen, excludingApplications: own, exceptingWindows: [])
            }
            let cfg = screenConfiguration(frame, fps)
            let capture = SCStream(filter: filter, configuration: cfg, delegate: self)
            try capture.addStreamOutput(self, type: .screen, sampleHandlerQueue: frames)
            guard
                withScreen({
                    if active !== self { return false }
                    stream = capture
                    return true
                })
            else { return }
            try await capture.startCapture()
            if !withScreen({ active === self }) {
                try? await capture.stopCapture()
                return
            }
            monitor(filter, ProcessInfo.processInfo.systemUptime)
        } catch { fail("屏幕采集失败。Capture failed: \(error.localizedDescription)") }
    }
    // Some releases of SCK stop delivering buffers on a static desktop. An
    // independent, bounded snapshot refreshes the same filter in that case.
    // A response to an old request can never overwrite a newer stream frame.
    private func monitor(_ filter: SCContentFilter, _ started: TimeInterval) {
        frames.asyncAfter(deadline: .now() + 0.75) { [weak self] in
            guard let self, withScreen({ active === self }) else { return }
            let last = withScreen { self.lastSignal }
            let elapsed = ProcessInfo.processInfo.systemUptime - max(started, last)
            guard elapsed < 4 && CGPreflightScreenCaptureAccess() else {
                self.fail("画面更新超时或权限已撤销，请重新开始。Screen unavailable.")
                return
            }
            if elapsed > 1 && !self.fallback {
                self.fallback = true
                SCScreenshotManager.captureSampleBuffer(
                    contentFilter: filter, configuration: screenConfiguration(self.frame, self.fps)
                ) { [weak self] sample, _ in
                    guard let self else { return }
                    self.frames.async {
                        self.fallback = false
                        guard withScreen({ active === self && self.lastSignal == last }), let sample else { return }
                        self.accept(sample)
                    }
                }
            }
            self.monitor(filter, started)
        }
    }
    func stream(_ stream: SCStream, didStopWithError error: Error) { fail(error.localizedDescription) }
    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType)
    {
        guard type == .screen, sampleBuffer.isValid,
            let info = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]],
            let raw = info.first?[.status] as? Int, let status = SCFrameStatus(rawValue: raw)
        else { return }
        if status == .blank || status == .suspended || status == .stopped {
            fail("屏幕不可用，已暂停。Display not available.")
            return
        }
        if status == .idle {
            withScreen { if active === self && validFrame { lastSignal = ProcessInfo.processInfo.systemUptime } }
        }
        guard status == .complete else { return }
        accept(sampleBuffer)
    }
    private func accept(_ sampleBuffer: CMSampleBuffer) {
        guard let buf = sampleBuffer.imageBuffer,
            CVPixelBufferGetPixelFormatType(buf) == kCVPixelFormatType_32BGRA,
            CVPixelBufferGetWidth(buf) == Int(frame.width), CVPixelBufferGetHeight(buf) == Int(frame.height),
            CVPixelBufferLockBaseAddress(buf, .readOnly) == kCVReturnSuccess
        else { return }
        defer { CVPixelBufferUnlockBaseAddress(buf, .readOnly) }
        guard let ptr = CVPixelBufferGetBaseAddress(buf)?.assumingMemoryBound(to: UInt8.self),
            withScreen({ active === self })
        else { return }
        let stride = CVPixelBufferGetBytesPerRow(buf)
        var visible = false
        for y in Swift.stride(from: 0, to: Int(frame.height), by: max(1, Int(frame.height) / 32)) {
            for x in Swift.stride(from: 0, to: Int(frame.width), by: max(1, Int(frame.width) / 48)) {
                let i = y * stride + 4 * x
                if ptr[i] > 5 || ptr[i + 1] > 5 || ptr[i + 2] > 5 {
                    visible = true
                    break
                }
            }
            if visible { break }
        }
        guard visible else {
            fail("画面全黑，已停止操作。Blank screen.")
            return
        }
        sh_frame(token, ptr, Int32(frame.width), Int32(frame.height), Int32(stride))
        withScreen {
            if active === self {
                validFrame = true
                lastSignal = ProcessInfo.processInfo.systemUptime
            }
        }
    }
}
@_cdecl("sh_screen")
func screenStart(_ token: UInt64, _ x: Int32, _ y: Int32, _ w: Int32, _ h: Int32, _ fps: UInt32) {
    let next = DisplayCapture(token, CGRect(x: Int(x), y: Int(y), width: Int(w), height: Int(h)), Int(fps))
    let old = withScreen { () -> DisplayCapture? in
        let old = active
        active = next
        validFrame = false
        return old
    }
    old?.stop()
    Task { await next.start() }
}
@_cdecl("sh_screen_stop")
func screenStop(_ token: UInt64) {
    let old = withScreen { () -> DisplayCapture? in
        guard active?.token == token else { return nil }
        let old = active
        active = nil
        validFrame = false
        return old
    }
    old?.stop()
}

func privateGridStream(_ id: CGWindowID, _ bounds: CGRect) async -> UInt64 {
    let t = sh_grid_begin(Int32(bounds.minX), Int32(bounds.minY), Int32(bounds.width), Int32(bounds.height))
    guard t != 0 else { return 0 }
    let capture = DisplayCapture(t, bounds, 15, only: id)
    guard
        withScreen({
            if active != nil { return false }
            active = capture
            validFrame = false
            return true
        })
    else {
        sh_grid_end(t)
        return 0
    }
    await capture.start()
    return t
}
