import AppKit
import WebKit

// Invoked by scripts/check-ui.sh with an empty, isolated test home. Only the
// app's own views are rendered. No screen API or other application is read.
enum UITest {
    static let enabled = ProcessInfo.processInfo.environment["SAYHAND_UI_TEST"] == "1"
    static var path: URL? {
        guard enabled, let home = ProcessInfo.processInfo.environment["SAYHAND_HOME"] else { return nil }
        let path = URL(fileURLWithPath: home)
        guard FileManager.default.fileExists(atPath: path.appendingPathComponent(".ui-fixture").path) else {
            return nil
        }
        return path
    }
    static func save(_ bitmap: NSBitmapImageRep?, _ name: String) -> Bool {
        guard let dest = path?.appendingPathComponent(name + ".png"),
            let data = bitmap?.representation(using: .png, properties: [:])
        else { return false }
        do {
            try data.write(to: dest, options: .atomic)
            return true
        } catch { return false }
    }
    static func snapshot(_ view: NSView?, _ name: String) -> Bool {
        guard let v = view else { return false }
        v.layoutSubtreeIfNeeded()
        guard v.bounds.width > 5, v.bounds.height > 5, let image = v.bitmapImageRepForCachingDisplay(in: v.bounds)
        else { return false }
        v.cacheDisplay(in: v.bounds, to: image)
        if name == "controls" || name == "permissions" {
            // cacheDisplay alone leaves the transparent pixels that the actual
            // NSWindow supplies. Include the system window material for review.
            let canvas = NSImage(size: v.bounds.size)
            v.effectiveAppearance.performAsCurrentDrawingAppearance {
                canvas.lockFocus()
                NSColor.windowBackgroundColor.setFill()
                NSRect(origin: .zero, size: v.bounds.size).fill()
                image.draw(
                    in: NSRect(origin: .zero, size: v.bounds.size), from: .zero, operation: .sourceOver,
                    fraction: 1, respectFlipped: false, hints: nil)
                canvas.unlockFocus()
            }
            guard let tiff = canvas.tiffRepresentation else { return false }
            return save(NSBitmapImageRep(data: tiff), name)
        }
        return save(image, name)
    }
    // Checking DOM nodes alone misses a blank WebKit surface. Verify both the
    // presented document and its pixels below the navigation bar. Temporary
    // WebKit stalls are allowed only while waiting for a fresh frame.
    @MainActor
    private static func capturePage(_ page: WKWebView, _ name: String, action: String) async throws -> Bool {
        let options = WKSnapshotConfiguration()
        options.afterScreenUpdates = true
        for _ in 0..<16 {
            try await Task.sleep(nanoseconds: 180_000_000)
            let check = """
                (() => {
                    const button = document.getElementById('\(action)');
                    const area = button?.getBoundingClientRect();
                    const root = document.documentElement;
                    if (!area || area.width < 6 || area.height < 6 ||
                        area.top < 0 || area.bottom > innerHeight + 1 ||
                        root.scrollWidth > innerWidth + 1) return false;
                    for (let p = button; p; p = p.parentElement) {
                        const s = getComputedStyle(p);
                        if (s.display === 'none' || s.visibility !== 'visible' || Number(s.opacity) < .8)
                            return false;
                    }
                    return true;
                })()
                """
            guard try await page.evaluateJavaScript(check) as? Bool == true else { continue }
            let snap = try await page.takeSnapshot(configuration: options)
            guard let cg = snap.cgImage(forProposedRect: nil, context: nil, hints: nil),
                let ctx = CGContext(
                    data: nil, width: 220, height: 336, bitsPerComponent: 8, bytesPerRow: 220 * 4,
                    space: CGColorSpaceCreateDeviceRGB(),
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
                let data = ctx.data?.assumingMemoryBound(to: UInt8.self)
            else { return false }
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: 220, height: 336))
            var ink = 0
            var rows = 0
            for y in 25..<326 {
                let edge = y * 220 * 4
                var line = 0
                for x in 12..<208 {
                    let at = edge + x * 4
                    if abs(Int(data[at]) - Int(data[edge])) +
                        abs(Int(data[at + 1]) - Int(data[edge + 1])) +
                        abs(Int(data[at + 2]) - Int(data[edge + 2])) > 120 {
                        line += 1
                    }
                }
                if line >= 4 { rows += 1 }
                ink += line
            }
            guard ink > 220, rows > 16 else { continue }
            print("UI_PIXELS \(name) ink=\(ink) rows=\(rows)")
            return save(NSBitmapImageRep(cgImage: cg), name)
        }
        print("UI_MISSING_CONTENT \(name)")
        return false
    }
    @MainActor
    static func inspectLive(_ ui: Desktop) -> Bool {
        // Three successive utterances while the same task is running.
        // Exercise the actual bridge handlers, including redundant face
        // notifications, rather than changing the labels directly.
        var busy: Payload = [
            "live": true, "mic": true, "up": true, "stage": "click", "display_number": 2,
            "bar": ["stop": true, "text": tr("执行中", "Working")] as Payload
        ]
        ui.receive("face", busy)
        guard let panel = ui.hud.viewForInspection else { return false }
        for db in [-53, -41, -31, -21, -36, -30, -22, -38] { ui.receive("voiceMeter", db) }
        let strip = ui.hud.liveStrip
        guard strip.visibleText.first == tr("正在听", "Listening") else { return false }
        guard snapshot(panel, "live-listen") else { return false }
        for phrase in [tr("打开日历", "Open Calendar"), tr("切到周视图", "Show week view"),
                       tr("再看看周三下午", "Check Wednesday afternoon")] {
            ui.receive("voiceWords", phrase)
            ui.receive("voiceReceipt", "accepted")
            for i in 0..<16 {
                busy["hears"] = i % 2 == 0
                ui.receive("face", busy)
                ui.receive("voiceMeter", -25 - (i * 13 % 23))
            }
            guard ui.hud.viewForInspection === panel,
                  strip.visibleText == [tr("正在听", "Listening"), phrase, tr("正在点击", "Clicking"),
                                         tr("屏幕 2", "Display 2"), tr("已接收", "Received")] else { return false }
        }
        guard snapshot(panel, "live-busy"), let host = panel.window else { return false }
        let covered = desktopRect(host.frame)
        let point = [Int(covered.midX), Int(covered.midY)]
        ui.receive("pointerTarget", point)
        guard !desktopRect(host.frame).intersects(covered) else { return false }
        let after = host.frame
        ui.receive("pointerTarget", point)
        guard host.frame == after, ui.hud.viewForInspection === panel else { return false }
        busy["stage"] = "locate"
        ui.receive("face", busy)
        ui.receive("voiceReceipt", "sent")
        guard strip.visibleText[0] == tr("正在听", "Listening"),
              strip.visibleText[4] == tr("已提交", "Submitted"),
              strip.visibleText[2] == tr("正在定位目标", "Finding target"),
              ui.hud.viewForInspection === panel,
              snapshot(panel, "live-sent") else { return false }
        ui.receive("voiceClear", true)
        guard !strip.visibleText.contains(tr("再看看周三下午", "Check Wednesday afternoon")) else { return false }
        ui.receive("voiceWords", tr("切到窗口", "Switch windows"))
        ui.receive("face", ["mic": false, "live": true, "lost": true] as Payload)
        ui.receive("voiceReceipt", "sent")
        guard !strip.visibleText.contains(tr("切到窗口", "Switch windows")) else { return false }
        print("UI_LIVE_OK 3 utterances, stable layout, separate microphone and action, cleared on disconnect")
        return true
    }

    @MainActor
    static func inspect(_ page: WKWebView) async -> Bool {
        do {
            let result = try await page.evaluateJavaScript(
                """
                (function(){
                    const p=document.getElementById('page');
                    return Boolean(p?.innerText.trim() && p.querySelector('button') &&
                        document.getElementById('ball') && document.getElementById('mac-practice') &&
                        typeof window.receive==='function' &&
                        document.documentElement.scrollWidth<=window.innerWidth+1 &&
                        document.querySelector('meta[http-equiv="Content-Security-Policy"]'));
                })()
                """)
            guard result as? Bool == true else { return false }
            guard path != nil else { return true }
            guard try await capturePage(page, "guide", action: "next") else { return false }
            let walked = try await page.evaluateJavaScript(
                """
                (function(){
                    const before=view.page;
                    document.querySelector('#next')?.click();
                    return before==='hello' && before!==view.page && !!document.querySelector('button');
                })()
                """)
            guard walked as? Bool == true else {
                print("UI walk failed")
                return false
            }
            guard try await capturePage(page, "account", action: "f-api") else { return false }
            let api = try await page.evaluateJavaScript(
                """
                (function(){
                    document.querySelector("#f-api")?.click();
                    return view.page==="key" && document.querySelector("#key")?.type==="password" &&
                        document.querySelector("#connect")?.disabled && !!document.querySelector("#mac-controls") &&
                        !!document.querySelector("#mac-permissions") && !!document.querySelector(".mac-detail");
                })()
                """)
            guard api as? Bool == true else {
                print("UI credential form failed")
                return false
            }
            guard try await capturePage(page, "key", action: "connect") else { return false }
            let ui = Desktop.shared
            ui.controls.show([
                "model": "Offline Test", "hold": tr("右 Option", "Right Option"),
                "fields": [
                    "daily": 2.5, "total": 5.0, "confirm_each": true, "ask_first": true, "film": true,
                    "resume": true, "history": true,
                ] as Payload,
            ])
            ui.hud.gui = true
            ui.hud.working = true
            ui.hud.off = false
            ui.hud.face = ["mic": true, "hears": true, "sharing": true]
            ui.hud.bar = ["stop": true, "text": tr("把会议改到周三", "Move the meeting to Wednesday")]
            ui.hud.update()
            try await Task.sleep(nanoseconds: 180_000_000)
            guard snapshot(ui.controls.window?.contentView, "controls"), snapshot(ui.hud.viewForInspection, "task")
            else { return false }
            guard inspectLive(ui) else { return false }
            ui.hud.face = [
                "question": tr("允许在测试文档中输入“周三开会”吗？", "Type “Meeting on Wednesday” in the test document?")
            ]
            ui.hud.update()
            try await Task.sleep(nanoseconds: 120_000_000)
            guard snapshot(ui.hud.viewForInspection, "confirm") else { return false }
            ui.controls.close()
            ui.access.show()
            guard snapshot(ui.access.viewForInspection, "permissions") else { return false }
            return true
        } catch {
            print("UI test error: \(error.localizedDescription)")
            return false
        }
    }
}
