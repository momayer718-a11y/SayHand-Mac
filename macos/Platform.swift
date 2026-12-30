import AVFoundation
import AppKit
import CoreGraphics
import ScreenCaptureKit
import SystemConfiguration
@preconcurrency import WebKit

@_cdecl("sh_native_version")
func nativeVersion() -> UInt32 { UInt32(SH_BRIDGE_ABI) }
typealias Payload = [String: Any]
func jsonString(_ object: Any) -> String {
    guard JSONSerialization.isValidJSONObject(object),
        let data = try? JSONSerialization.data(withJSONObject: object)
    else { return "{}" }
    return String(decoding: data, as: UTF8.self)
}
func object(_ s: String) -> Payload {
    (try? JSONSerialization.jsonObject(with: Data(s.utf8))) as? Payload ?? [:]
}
func send(_ name: String, _ value: String = "") {
    name.withCString { n in value.withCString { v in sh_command(n, v) } }
}
func mainSync<T>(_ block: () -> T) -> T {
    if Thread.isMainThread { return block() }
    return DispatchQueue.main.sync(execute: block)
}
func proxyInfo() -> Payload {
    let p = CFNetworkCopySystemProxySettings()?.takeRetainedValue() as? Payload ?? [:]
    var servers = [String]()
    for scheme in ["HTTP", "HTTPS"] {
        if p[scheme + "Enable"] as? Int == 1, let host = p[scheme + "Proxy"] as? String,
            let port = p[scheme + "Port"] as? Int
        {
            servers.append("\(scheme.lowercased())=\(host):\(port)")
        }
    }
    var skip = p["ExceptionsList"] as? [String] ?? []
    if p["ExcludeSimpleHostnames"] as? Int == 1 { skip.append("<local>") }
    return ["server": servers.joined(separator: ";"), "bypass": skip.joined(separator: ";")]
}
@_cdecl("sh_audio_access")
func microphoneAccess() -> Bool {
    AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
}
func permissions() -> Payload {
    [
        "screen": CGPreflightScreenCaptureAccess(), "post": CGPreflightPostEventAccess(),
        "accessibility": AXIsProcessTrusted(), "listen": CGPreflightListenEventAccess(),
        "mic": microphoneAccess(),
    ]
}

func desktopScreens() -> [(CGDirectDisplayID, CGRect)] {
    var ids = [CGDirectDisplayID](repeating: 0, count: 32)
    var count: UInt32 = 0
    guard CGGetActiveDisplayList(UInt32(ids.count), &ids, &count) == .success else { return [] }
    return ids.prefix(Int(count)).filter { CGDisplayMirrorsDisplay($0) == kCGNullDirectDisplay }.map {
        ($0, CGDisplayBounds($0))
    }
}
func desktopRect(_ frame: CGRect) -> CGRect {
    CGRect(
        x: frame.minX, y: CGDisplayBounds(CGMainDisplayID()).height - frame.maxY, width: frame.width,
        height: frame.height)
}
func safeForeground() -> Bool {
    guard let app = NSWorkspace.shared.frontmostApplication, app.processIdentifier != getpid() else { return false }
    let denied: Set<String> = [
        "app.sayhand.mac", "com.apple.systempreferences", "com.apple.SecurityAgent", "com.apple.loginwindow",
        "com.apple.keychainaccess", "com.apple.Passwords", "com.apple.LocalAuthentication.UIAgent",
        "com.apple.CoreServicesUIAgent",
    ]
    return !denied.contains(app.bundleIdentifier ?? "")
}
func frontWindow() -> Payload {
    guard let app = NSWorkspace.shared.frontmostApplication else { return [:] }
    let pid = app.processIdentifier
    let id = UInt64(UInt32(bitPattern: pid)) << 32
    var result: Payload = ["id": id, "title": app.localizedName ?? ""]
    guard
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [Payload]
    else { return result }
    for w in windows {
        guard w[kCGWindowOwnerPID as String] as? Int32 == pid, w[kCGWindowLayer as String] as? Int == 0,
            let n = w[kCGWindowNumber as String] as? UInt32,
            let b = w[kCGWindowBounds as String] as? [String: Double],
            let x = b["X"], let y = b["Y"], let width = b["Width"], let height = b["Height"], width > 1, height > 1
        else { continue }
        result["id"] = id | UInt64(n)
        result["x"] = Int(x)
        result["y"] = Int(y)
        result["right"] = Int(x + width)
        result["bottom"] = Int(y + height)
        if let title = w[kCGWindowName as String] as? String, !title.isEmpty { result["title"] = title }
        break
    }
    return result
}

struct InstalledApp {
    let url: URL
    let displayName: String
    let names: Set<String>
}
func installedApps() -> [InstalledApp] {
    let fm = FileManager.default
    var apps = [InstalledApp]()
    var found = Set<String>()
    let roots = [
        "/Applications", "/System/Applications",
        fm.homeDirectoryForCurrentUser.appendingPathComponent("Applications").path, "/System/Library/CoreServices",
    ]
    for root in roots {
        guard
            let items = fm.enumerator(
                at: URL(fileURLWithPath: root), includingPropertiesForKeys: [.isApplicationKey],
                options: [.skipsHiddenFiles, .skipsPackageDescendants])
        else { continue }
        for case let url as URL in items {
            if items.level > 2 {
                items.skipDescendants()
                continue
            }
            guard url.pathExtension.lowercased() == "app" else { continue }
            items.skipDescendants()
            guard let bundle = Bundle(url: url), let id = bundle.bundleIdentifier,
                id != Bundle.main.bundleIdentifier,
                found.insert(url.resolvingSymlinksInPath().path).inserted
            else { continue }
            let name = url.deletingPathExtension().lastPathComponent
            let local = (fm.displayName(atPath: url.path) as NSString).deletingPathExtension
            var names = Set([name, local, id, url.lastPathComponent])
            for k in ["CFBundleDisplayName", "CFBundleName"] {
                if let value = bundle.object(forInfoDictionaryKey: k) as? String { names.insert(value) }
            }
            if let alias = [
                "com.apple.TextEdit": "文本编辑", "com.apple.finder": "访达", "com.apple.calculator": "计算器",
                "com.apple.Safari": "Safari浏览器", "com.apple.Notes": "备忘录", "com.apple.systempreferences": "系统设置",
                "com.apple.Preview": "预览", "com.apple.Terminal": "终端",
            ][id] {
                names.insert(alias)
            }
            apps.append(InstalledApp(url: url, displayName: local, names: names))
        }
    }
    return apps
}
// Avoid walking every application directory on the timing-critical path.
// These are exact system bundle IDs, with no resolver for arbitrary paths.
// Verify both the location and the ID on this OS version before using it.
private let builtInPaths = [
        "com.apple.iCal": "Applications/Calendar.app",
        "com.apple.calculator": "Applications/Calculator.app",
        "com.apple.Notes": "Applications/Notes.app",
        "com.apple.finder": "Library/CoreServices/Finder.app",
        "com.apple.TextEdit": "Applications/TextEdit.app",
        "com.apple.Preview": "Applications/Preview.app",
        "com.apple.systempreferences": "Applications/System Settings.app",
        "com.apple.reminders": "Applications/Reminders.app",
        "com.apple.clock": "Applications/Clock.app",
        "com.apple.weather": "Applications/Weather.app",
        "com.apple.Maps": "Applications/Maps.app",
]

private func builtInApp(_ id: String, path: String) -> URL? {
    let url = URL(fileURLWithPath: "/System/" + path, isDirectory: true).resolvingSymlinksInPath()
    guard url.path.hasPrefix("/System/"), Bundle(url: url)?.bundleIdentifier == id else { return nil }
    return url
}

@_cdecl("sh_open_app")
func openApp(_ s: UnsafePointer<CChar>, _ generation: UInt64) -> Int32 {
    autoreleasepool {
        guard inputReady(), sh_authorized(generation) else { return 0 }
        let name = String(cString: s).trimmingCharacters(in: .whitespacesAndNewlines)
        let target: URL
        if let path = builtInPaths[name] {
            guard let exact = builtInApp(name, path: path) else { return 0 }
            target = exact
        } else {
            let matches = installedApps().filter {
                $0.names.contains(where: { $0.caseInsensitiveCompare(name) == .orderedSame })
            }
            guard matches.count == 1 else { return matches.isEmpty ? 0 : -1 }
            target = matches[0].url
        }
        let done = DispatchSemaphore(value: 0)
        final class OpenResult { var pid: Int32 = 0 }
        let result = OpenResult()
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        config.addsToRecentItems = false
        guard inputReady(), sh_authorized(generation) else { return 0 }
        NSWorkspace.shared.openApplication(at: target, configuration: config) { app, _ in
            result.pid = app?.processIdentifier ?? 0
            done.signal()
        }
        return done.wait(timeout: .now() + 5) == .success ? result.pid : 0
    }
}
@_cdecl("sh_query")
func queryPlatform(_ name: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>? {
    autoreleasepool {
        let result: Any
        switch String(cString: name) {
        case "front": result = frontWindow()
        case "displays":
            result = desktopScreens().map { id, b in
                [
                    "x": Int(b.minX), "y": Int(b.minY), "w": Int(b.width), "h": Int(b.height),
                    "primary": id == CGMainDisplayID(),
                ] as Payload
            }
        case "env":
            var flags = SCNetworkReachabilityFlags()
            var target = sockaddr_in()
            target.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            target.sin_family = sa_family_t(AF_INET)
            let route = withUnsafePointer(to: &target) { p in
                p.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    SCNetworkReachabilityCreateWithAddress(nil, $0)
                }
            }
            let online =
                route.map { SCNetworkReachabilityGetFlags($0, &flags) && flags.contains(.reachable) } ?? true
            result = ["zh": Locale.preferredLanguages.first?.hasPrefix("zh") ?? false, "online": online]
        case "apps": result = installedApps().map { $0.displayName }.sorted()
        case "proxy": result = proxyInfo()
        case "permissions": result = permissions()
        default: result = [:]
        }
        return strdup(jsonString(result))
    }
}
