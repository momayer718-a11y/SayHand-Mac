// Render only the bundled HTML into fixtures. No screen APIs or input events.
import AppKit
@preconcurrency import WebKit

enum LabError: Error { case invalidDocument, noPixels, noData }
@MainActor
final class Renderer: NSObject, WKNavigationDelegate {
  let out: URL
  let audit: String
  let selected: Int
  var progress = "WebKit loading"
  let page: WKWebView
  let panel: NSPanel
  init(out: URL, audit: String, selected: Int) {
    self.audit = audit
    self.out = out
    self.selected = selected
    let rect = NSRect(x: 0, y: 0, width: 1280, height: 800)
    let cfg = WKWebViewConfiguration()
    cfg.websiteDataStore = .nonPersistent()
    cfg.preferences.javaScriptCanOpenWindowsAutomatically = false
    page = WKWebView(frame: rect, configuration: cfg)
    panel = NSPanel(
      contentRect: rect, styleMask: [.borderless, .nonactivatingPanel],
      backing: .buffered, defer: false)
    super.init()
    page.navigationDelegate = self
    panel.ignoresMouseEvents = true
    panel.contentView = page
    panel.setFrameOrigin(NSPoint(x: -30000, y: -30000))
    panel.orderBack(nil)
  }
  func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    print("WebKit process exited at", progress)
    exit(1)
  }
  func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
    print("WebKit load failed", error)
    exit(1)
  }
  func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
    print("WebKit navigation failed", error)
    exit(1)
  }
  func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    Task { @MainActor in
      do {
        try await render()
        exit(0)
      } catch {
        print("Lab error", error)
        exit(1)
      }
    }
  }
  func render() async throws {
    progress = "catalog"
    guard let cases = try await page.evaluateJavaScript("window.lab.catalog()") as? [[String: Any]],
      cases.count == 10
    else { throw LabError.invalidDocument }
    var frames = [[String: Any]]()
    for (i, entry) in cases.enumerated() {
      if selected != 0 && i + 1 != selected { continue }
      guard let steps = entry["steps"] as? Int else { throw LabError.invalidDocument }
      for j in 0...steps {
        if i == 8 && j == steps { continue }  // teaching is an overlay, with no page transition
        let name = "case\(i+1)_\(j)"
        progress = "JavaScript " + name
        guard
          let action = try await page.evaluateJavaScript("window.lab.show(\(i),\(j))")
            as? [String: Any]
        else { throw LabError.invalidDocument }
        try await Task.sleep(nanoseconds: 55_000_000)
        progress = "snapshot " + name
        let cfg = WKSnapshotConfiguration()
        cfg.afterScreenUpdates = true
        cfg.rect = page.bounds
        let snap = try await page.takeSnapshot(configuration: cfg)
        guard let im = snap.cgImage(forProposedRect: nil, context: nil, hints: nil),
          let ctx = CGContext(
            data: nil, width: 1280, height: 800, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { throw LabError.noPixels }
        ctx.interpolationQuality = .high
        ctx.draw(im, in: CGRect(x: 0, y: 0, width: 1280, height: 800))
        guard let cg = ctx.makeImage(),
          let data = NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:]),
          data.count > 10000
        else { throw LabError.noData }
        try data.write(to: out.appendingPathComponent(name + ".png"), options: .atomic)
        frames.append(["name": name, "index": i, "stage": j, "action": action])
      }
    }
    progress = "independent DOM checks"
    guard let outcomes = try await page.evaluateJavaScript(audit) as? [[String: Any]],
      outcomes.count == 10, outcomes.allSatisfy({ $0["passed"] as? Bool == true })
    else { throw LabError.invalidDocument }
    let result = try JSONSerialization.data(withJSONObject: outcomes, options: [.prettyPrinted, .sortedKeys])
    try result.write(to: out.appendingPathComponent("dom.json"), options: .atomic)
    print("Checked all 10 exercises in WebKit")
    let output = try JSONSerialization.data(
      withJSONObject: ["cases": cases, "frames": frames], options: [.prettyPrinted, .sortedKeys])
    try output.write(to: out.appendingPathComponent("catalog.json"), options: .atomic)
    print("Rendered \(frames.count) frames for \(selected == 0 ? cases.count : 1) exercises at 1280 × 800")
  }
}
@main struct LabMain {
  @MainActor static func main() throws {
    let app = NSApplication.shared
    app.setActivationPolicy(.prohibited)
    let hideHints = CommandLine.arguments.count == 6 && CommandLine.arguments[5] == "--no-hints"
    guard CommandLine.arguments.count == 5 || hideHints, let selected = Int(CommandLine.arguments[4]),
      (0...10).contains(selected) else { exit(64) }
    let audit = try String(contentsOfFile: CommandLine.arguments[3], encoding: .utf8)
    let view = Renderer(out: URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true), audit: audit, selected: selected)
    var html = try String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8)
    if hideHints {
      // Leave the layout, action hit boxes and DOM checks intact. The model
      // must take the instruction from the supplied text or audio only.
      let instruction = "get('instruction').textContent=query;"
      guard html.components(separatedBy: instruction).count == 2,
        html.components(separatedBy: "</style>").count == 2 else { throw LabError.invalidDocument }
      html = html.replacingOccurrences(of: instruction, with: "get('instruction').textContent='桌面';")
      html = html.replacingOccurrences(of: "</style>", with:
        "header,footer,#nav,#instruction,#position,#page > p{visibility:hidden!important}</style>")
    }
    view.page.loadHTMLString(html, baseURL: nil)
    DispatchQueue.main.asyncAfter(deadline: .now() + 100) {
      print("Timed out rendering the private page at",view.progress)
      exit(1)
    }
    withExtendedLifetime(view) { app.run() }
  }
}
