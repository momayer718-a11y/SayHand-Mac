"""Extract the Mac input encoder for offscreen AppKit tests only."""
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]

def encoder():
    source = (ROOT/"macos/Input.swift").read_text()
    def section(a, b):
        if source.count(a) != 1 or source.count(b) != 1:
            raise RuntimeError("Mac input encoder changed. Review test sections.")
        return source[source.index(a):source.index(b)]
    fragment = (section("let keyPairs:", '@_cdecl("sh_ready")')
                + section("func unicodePair(", "private let watched:"))
    # No system output and no fallback reads of the actual mouse or keyboard.
    for a,b in [
        ("e.post(tap: .cghidEventTap)", "recordNative(e)"),
        (" ?? CGEvent(source: nil)?.location", ""),
        ("CGEventSource.flagsState(.hidSystemState)", "CGEventFlags()"),
    ]:
        if fragment.count(a) != 1:
            raise RuntimeError("Unexpected input path")
        fragment = fragment.replace(a, b)
    if re.search(r'(\.post\b|postToPid|\.tapCreate|CGEventPost|CGWarp|CGAssociate|NSEvent\.add|\.performSelector|SHPostSelf|\.openApplication|hidSystemState)', fragment):
        raise RuntimeError("This test can only consume private events")
    return fragment

def isolated_sources():
    header = (ROOT/"macos/Bridge.h").read_text().split("// Native diagnostic only.")[0]
    draw = (ROOT/"macos/Drawing.swift").read_text()
    if draw.count("private final class AnnotationLayer") != 1:
        raise ValueError("Review the drawing module")
    source = ((ROOT/"scripts/isolated-controls.swift").read_text() + "\n" + encoder() + "\n"
              + draw.split("private final class AnnotationLayer")[0])
    if re.search(r"\b(NSWorkspace|CGWindow|CGDisplay|SCStream|NSPasteboard|NSScreen|AVCapture|NSAppleScript|AXUIElement|CGPreflight|SHPostSelf|CGWarp)\w*|\.orderFront|\.makeKey|\.activate\(|\.post\b|\.tapCreate|\.addGlobalMonitor", source + header):
        raise ValueError("Unexpected desktop access in test bridge")
    return header, source

def check_imports(executable):
    imports = subprocess.check_output(["/usr/bin/nm", "-u", executable], text=True)
    unexpected = re.search(r"CGEventPost|CGEventTapCreate|CGWarpMouse|CGAssociateMouse|CGWindowList|CGDisplayStream|CGDisplayCreateImage|SCShareableContent|SCScreenshotManager|AXUIElement|NSWorkspace|NSAppleScript|AVCaptureDevice", imports)
    if unexpected:
        raise RuntimeError("Unexpected desktop access in isolated build: " + unexpected[0])
