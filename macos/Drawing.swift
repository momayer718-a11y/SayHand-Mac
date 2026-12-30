import AppKit

private let bgraInfo = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
private let rgb = CGColorSpaceCreateDeviceRGB()
private let textOpts: NSString.DrawingOptions = [.usesLineFragmentOrigin, .usesFontLeading]
private func style(_ size: CGFloat, _ centered: Bool = false) -> [NSAttributedString.Key: Any] {
    let para = NSMutableParagraphStyle()
    para.lineBreakMode = .byWordWrapping
    para.alignment = centered ? .center : .left
    return [.font: NSFont.systemFont(ofSize: max(1, size), weight: .medium), .paragraphStyle: para]
}
@_cdecl("sh_text")
func measureText(
    _ s: UnsafePointer<CChar>, _ font: Float, _ maxWidth: Float, _ w: UnsafeMutablePointer<Float>,
    _ h: UnsafeMutablePointer<Float>
) {
    autoreleasepool {
        let str = String(cString: s) as NSString
        let box = str.boundingRect(
            with: NSSize(width: CGFloat(max(1, maxWidth)), height: 100000), options: textOpts,
            attributes: style(CGFloat(font)))
        w.pointee = min(maxWidth, ceil(Float(box.width)))
        h.pointee = ceil(Float(box.height))
    }
}
private func rgba(_ value: Any?, _ alpha: CGFloat) -> NSColor {
    guard let c = value as? [Double], c.count == 3 else { return .clear }
    return NSColor(deviceRed: c[0] / 255, green: c[1] / 255, blue: c[2] / 255, alpha: alpha)
}
private func rectangle(_ value: Any?) -> CGRect {
    guard let r = value as? [Double], r.count == 4 else { return .zero }
    return CGRect(x: r[0], y: r[1], width: max(0, r[2] - r[0]), height: max(0, r[3] - r[1]))
}
private func drawText(_ a: Payload, _ alpha: CGFloat) {
    let r = rectangle(a["area"])
    guard let offsets = a["pad"] as? [Double], offsets.count == 2,
        let fontSize = a["font"] as? Double, let text = a["text"] as? String
    else { return }
    let pad = offsets.map { CGFloat($0) }
    let font = CGFloat(fontSize)
    let color = rgba(a["color"], alpha)
    let plate = rgba(a["plate"], alpha)
    let centered = a["center"] as? Bool ?? false
    if plate.alphaComponent > 0 {
        plate.setFill()
        let radius = min(r.height / 2, CGFloat(max(pad[1], 4)) * 1.65)
        NSBezierPath(roundedRect: r, xRadius: radius, yRadius: radius).fill()
    }
    let area = CGRect(
        x: r.minX + pad[0], y: r.minY + pad[1], width: max(1, r.width - 2 * pad[0] + 1), height: r.height + font)
    var attrs = style(font, centered)
    attrs[.foregroundColor] = color
    if plate.alphaComponent == 0 && !centered {
        attrs[.strokeWidth] = -6.5
        attrs[.strokeColor] =
            color.brightnessComponent > 0.5
            ? NSColor.black.withAlphaComponent(0.8 * alpha) : NSColor.white.withAlphaComponent(0.8 * alpha)
    }
    let drawn = NSMutableAttributedString(string: text, attributes: attrs)
    if let shown = a["shown"] as? Double {
        let soft = max(0.1, a["soft"] as? Double ?? 1)
        var at = 0
        for (i, letter) in text.enumerated() {
            let length = String(letter).utf16.count
            let opacity = min(1, max(0, (shown - Double(i)) / soft))
            if opacity < 1 {
                let range = NSRange(location: at, length: length)
                drawn.addAttribute(
                    .foregroundColor, value: color.withAlphaComponent(CGFloat(opacity) * alpha), range: range)
                drawn.removeAttribute(.strokeWidth, range: range)
            }
            at += length
        }
        if let dot = a["dot"] as? Double, dot > 0 {
            let prefix = String(text.prefix(max(0, Int(shown)))) as NSString
            let extent = prefix.boundingRect(with: area.size, options: textOpts, attributes: attrs)
            let d = font * 0.32 * CGFloat(dot)
            color.setFill()
            NSBezierPath(
                ovalIn: CGRect(
                    x: area.minX + min(extent.width, area.width - d),
                    y: area.minY + max(font * 0.5, extent.height - font * 0.6), width: d, height: d)
            ).fill()
        }
    }
    drawn.draw(with: area, options: textOpts)
}
@_cdecl("sh_draw")
func render(
    _ commands: UnsafePointer<CChar>, _ x: Int32, _ y: Int32, _ w: Int32, _ h: Int32,
    _ pixels: UnsafeMutablePointer<UInt8>
) -> Bool {
    autoreleasepool {
        guard
            let ctx = CGContext(
                data: pixels, width: Int(w), height: Int(h), bitsPerComponent: 8, bytesPerRow: Int(w) * 4,
                space: rgb, bitmapInfo: bgraInfo),
            let draws = (try? JSONSerialization.jsonObject(with: Data(String(cString: commands).utf8)))
                as? [Payload]
        else { return false }
        ctx.translateBy(x: -CGFloat(x), y: CGFloat(h) + CGFloat(y))
        ctx.scaleBy(x: 1, y: -1)
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: true)
        ctx.setLineCap(.round)
        ctx.setLineJoin(.round)
        for cmd in draws {
            guard let (op, payload) = cmd.first, let a = payload as? Payload else { continue }
            let alpha = CGFloat(a["alpha"] as? Double ?? 1)
            switch op {
            case "Fill":
                let r = rectangle(a["rect"])
                ctx.setFillColor(rgba(a["color"], alpha * 0.94).cgColor)
                if a["ellipse"] as? Bool == true { ctx.fillEllipse(in: r) } else { ctx.fill(r) }
            case "Stroke":
                guard let points = a["points"] as? [[Double]] else { continue }
                ctx.setStrokeColor(rgba(a["color"], alpha).cgColor)
                ctx.setLineWidth(CGFloat(a["width"] as? Double ?? 1))
                ctx.beginPath()
                for (i, p) in points.enumerated() where p.count == 2 {
                    let to = CGPoint(x: p[0], y: p[1])
                    if i == 0 { ctx.move(to: to) } else { ctx.addLine(to: to) }
                }
                ctx.strokePath()
            case "Text", "Writing": drawText(a, alpha)
            default: break
            }
        }
        ctx.flush()
        return true
    }
}
private final class AnnotationLayer {
    let window: NSPanel
    init() {
        window = NSPanel(
            contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        // Never scale the overlay on entry. Its marks refer to absolute screen points.
        window.animationBehavior = .none
        window.isOpaque = false
        window.backgroundColor = .clear
        window.ignoresMouseEvents = true
        window.hasShadow = false
        window.hidesOnDeactivate = false
        window.level = .statusBar
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        window.contentView?.wantsLayer = true
    }
    func show(_ frame: CGRect, _ image: CGImage?) {
        guard let image else {
            window.orderOut(nil)
            window.contentView?.layer?.contents = nil
            return
        }
        window.setFrame(desktopRect(frame), display: false)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        window.contentView?.layer?.contents = image
        CATransaction.commit()
        window.orderFrontRegardless()
    }
}
private var overlays = [Int32: AnnotationLayer]()
private let paintLock = NSLock()
private var pending = [Int32: (CGRect, CGImage?)]()
@_cdecl("sh_layer")
func showLayer(_ slot: Int32, _ x: Int32, _ y: Int32, _ w: Int32, _ h: Int32, _ p: UnsafePointer<UInt8>?) {
    var picture: CGImage?
    if let p, let provider = CGDataProvider(data: Data(bytes: p, count: Int(w) * Int(h) * 4) as CFData) {
        picture = CGImage(
            width: Int(w), height: Int(h), bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: Int(w) * 4,
            space: rgb, bitmapInfo: CGBitmapInfo(rawValue: bgraInfo), provider: provider, decode: nil,
            shouldInterpolate: false, intent: .defaultIntent)
    }
    let frame = CGRect(x: Int(x), y: Int(y), width: Int(w), height: Int(h))
    paintLock.lock()
    let queued = pending.updateValue((frame, picture), forKey: slot) != nil
    paintLock.unlock()
    if !queued {
        DispatchQueue.main.async {
            paintLock.lock()
            let current = pending.removeValue(forKey: slot)
            paintLock.unlock()
            guard let (whereTo, image) = current else { return }
            if overlays[slot] == nil && image != nil { overlays[slot] = AnnotationLayer() }
            overlays[slot]?.show(whereTo, image)
        }
    }
}
