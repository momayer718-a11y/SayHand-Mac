// Compiled only by check-cocoa.py. The generated source has no system input
// posting, tap installation or cursor-moving API. The foreground is fictional.
// NSEvent and NSTextView are real AppKit objects, bound to a private responder.
import AppKit
import CoreGraphics

var revision: UInt64 = 7
let expectedWindow: UInt64 = (UInt64(UInt32.max) << 32) | 45
var front = expectedWindow
var ready = true
var captured = [CGEvent]()
func recordNative(_ event: CGEvent) { captured.append(event) }
func inputReady() -> Bool { ready }
func sh_authorized(_ token: UInt64) -> Bool { token == revision }
func frontWindow() -> [String:Any] { ["id": front] }
func desktopRect(_ value: CGRect) -> CGRect { value }

func check(_ ok: Bool, _ label: String) {
    guard ok else {
        FileHandle.standardError.write(Data(("FAILED " + label + "\n").utf8))
        exit(1)
    }
}

@main
struct AppKitProbe {
    @MainActor static func main() {
        NSApplication.shared.setActivationPolicy(.prohibited)
        var testPair = [CGEventType]()
        let src = CGEventSource(stateID: .privateState)
        check(!unicodePair([65], src, allow: { false }) { testPair.append($0.type) }, "revoked unicode")
        check(testPair.isEmpty, "no press after revocation")
        var permitted = true
        check(unicodePair([65], src, allow: { permitted }) { event in
            testPair.append(event.type)
            permitted = false
        }, "cancel during press")
        check(testPair == [.keyDown, .keyUp], "up after cancel")
        print("COCOA_UNICODE revoke_before=ok release_after=ok")
        let initial = revision
        func send(_ kind: Int32, _ x: Int32, _ y: Int32, _ mods: UInt32 = 0,
                  _ w: UInt64 = expectedWindow, _ token: UInt64? = nil) -> Bool {
            postInput(kind, x, y, mods, token ?? initial, w)
        }
        func keys(_ string: String) -> Bool {
            string.unicodeScalars.allSatisfy { scalar in
                let u = Array(String(scalar).utf16)
                return send(3, Int32(u[0]), u.count > 1 ? Int32(u[1]) : 0)
            }
        }
        let box = NSTextView(frame: CGRect(x: 0, y: 0, width: 600, height: 150))
        box.isRichText = false
        box.isEditable = true
        box.isAutomaticQuoteSubstitutionEnabled = false
        box.isAutomaticDashSubstitutionEnabled = false
        box.isAutomaticTextReplacementEnabled = false
        box.isContinuousSpellCheckingEnabled = false
        func apply(_ text: String) {
            captured.removeAll()
            check(keys(text), "encode")
            check(captured.count == text.unicodeScalars.count * 2, "balanced key pairs")
            for (n, e) in captured.enumerated() {
                check(e.type == (n % 2 == 0 ? .keyDown : .keyUp), "down/up")
                guard e.type == .keyDown, let event = NSEvent(cgEvent:e) else { continue }
                box.interpretKeyEvents([event])
            }
        }
        let line = "周一上午十点开会 Mac e\u{0301} 🖐🏽"
        apply(line)
        check(Array(box.string.utf16) == Array(line.utf16), "Cocoa original text")
        box.setSelectedRange(NSRange(location:1, length:1))
        apply("三")
        check(box.string == line.replacingOccurrences(of:"周一",with:"周三"), "Cocoa correction")
        box.selectAll(nil)
        apply("周五下午见")
        check(box.string == "周五下午见", "Cocoa replacement")
        print("COCOA_TEXT unicode=ok correction=ok replace=ok")
        captured.removeAll()
        check(send(2, 0x5b, 1, 8) && send(2, 0x41, 1, 8), "command A")
        check(send(2, 0x41, 0, 8) && send(2, 0x5b, 0), "release command A")
        check(captured.count == 4, "key events")
        check(captured[1].flags.contains(.maskCommand), "command modifier")
        check(!captured[3].flags.contains(.maskCommand), "command released")
        check(!send(2, 0xffff, 1), "unmapped key")
        check(send(0, -172, 95) && send(1, 0, 1), "press")
        check(send(0, -60, 120, 16) && send(1, 0, -1, 16), "drag")
        check(captured[6].type == .leftMouseDragged, "drag kind")
        check(captured[7].location == CGPoint(x:-60,y:120), "drag release")
        check(send(1, 1, 1) && send(1, 1, -1, 32), "secondary")
        check(send(1, 0, 2) && send(1, 0, -2, 16), "double")
        check(captured.last?.getIntegerValueField(.mouseEventClickState) == 2, "click count")
        check(send(4,-3,0), "scroll")
        check(captured.last?.getIntegerValueField(.scrollWheelEventDeltaAxis1) == -3, "scroll delta")
        print("COCOA_EVENTS command=ok secondary=ok double=ok drag=ok scroll=ok")
        protectPanel("control", CGRect(x:-100,y:90,width:60,height:40))
        let n = captured.count
        check(!send(1,0,1) && !send(4,2,0), "protected surface")
        protectPanel("control",nil)
        front += 1
        check(!send(1,0,1) && !send(2,0x41,1) && !keys("错"), "changed focus")
        check(!send(0,25,25) && !send(0,50,25,16) && !send(4,1,0), "no return, drag or scroll in next window")
        front &= 0xffff_ffff_0000_0000
        check(!send(2,0x41,1,0,front) && !send(3,65,0,0,front), "no window")
        front = (UInt64(getpid()) << 32) | 12
        check(!send(2,0x41,1,0,front), "own app")
        front = expectedWindow
        ready = false
        check(!send(0,0,0) && !send(1,0,1) && !send(2,65,1) && !keys("错"), "lost readiness")
        ready = true
        check(captured.count == n, "no events emitted")
        check(send(2,0x5b,1,8) && send(1,0,1), "selection before takeover")
        revision += 1
        for _ in 0..<100 {
            check(!keys("错") && !send(2,65,1) && !send(1,0,1) && !send(0,50,12) && !send(4,3,0), "stale")
        }
        check(captured.count == n+2, "stale blocked")
        check(send(1,0,-1,16) && send(2,0x5b,0), "release still works")
        check(captured.count == n+4, "release count")
        check(send(3,65,0,0,expectedWindow,revision), "fresh job")
        print("COCOA_GUARD protected=ok focus=ok permission=ok stale=500/500 release=2/2 fresh=ok")
    }
}
