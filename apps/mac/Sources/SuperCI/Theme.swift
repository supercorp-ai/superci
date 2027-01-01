// The app's look, as the dashboard's and the 2026-12-17 design's: graphite surfaces in dark, white in light (as the
// system is set), blue for actions and running things, rounded cards, 12–13 pt labels and tabular digits; and the
// parts the window, the popover and pairing share.
import AppKit
import CoreText
import SwiftUI

/// SwiftUI's `State` as its property wrapper: the macOS 27 SDK makes `@State` a macro whose plugin only Xcode has,
/// and the wrapper is what it expands to, so the app also builds with the command-line tools alone.
typealias Kept = SwiftUI.State

/// Blue for actions, data and running things, as on the dashboard.
let superBlue = Color(red: 0x23 / 255, green: 0x76 / 255, blue: 1)

extension Color {
    /// One colour in light, another in dark, following the appearance it is drawn in.
    static func look(_ light: UInt32, _ dark: UInt32, _ lightAlpha: CGFloat = 1, _ darkAlpha: CGFloat = 1) -> Color {
        func ns(_ hex: UInt32, _ a: CGFloat) -> NSColor { NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: a) }
        return Color(nsColor: NSColor(name: nil) { $0.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? ns(dark, darkAlpha) : ns(light, lightAlpha) })
    }
    static let sidebar = look(0xEDEDEF, 0x1B1C1F)
    static let page = look(0xFFFFFF, 0x111214)
    static let card = look(0xF7F7F8, 0x18191C)
    static let hero = look(0xF2F2F4, 0x16171A)
    static let line = look(0x000000, 0xFFFFFF, 0.09, 0.08)
    static let softLine = look(0x000000, 0xFFFFFF, 0.06, 0.06)
    static let selection = look(0x000000, 0xFFFFFF, 0.075, 0.09)
    static let track = look(0x000000, 0xFFFFFF, 0.1, 0.12)
    static let good = look(0x1E9E4A, 0x4ADE80)
    static let warn = look(0xC2620A, 0xF5A524)
    static let bad = look(0xD93636, 0xF87171)
}

/// Inter, as the dashboard's text: the app's own copy (Regular, Medium and SemiBold, in its Resources), registered
/// for this process as it starts. A weight it has not falls to the nearest it has; with none registered, the system's.
extension Font {
    static func inter(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        let name = switch weight { case .semibold, .bold, .heavy, .black: "Inter-SemiBold"; case .medium: "Inter-Medium"; default: "Inter-Regular" }
        return registeredInter ? .custom(name, fixedSize: size) : .system(size: size, weight: weight)
    }
}

/// Whether the app's Inter was registered (`registerInter`).
nonisolated(unsafe) private(set) var registeredInter = false

/// Inter's files in the app's Resources, registered for this process only (nothing is installed on the Mac).
func registerInter() {
    let files = ["Inter-Regular", "Inter-Medium", "Inter-SemiBold"].compactMap { Bundle.main.url(forResource: $0, withExtension: "ttf") }
    guard files.count == 3 else { return }
    registeredInter = files.allSatisfy { CTFontManagerRegisterFontsForURL($0 as CFURL, .process, nil) }
}

/// Motion as the design's: short, eased; none when the system asks for less.
extension View {
    /// Does something every so many seconds while this view shows. (Never by a timer made in a view's body, or kept in the
    /// view: it starts again each time the view is drawn. The app's windows are drawn again every two seconds, so the one
    /// that had the recent jobs read every ten never came: issue 346.)
    func every(_ seconds: Double, _ what: @escaping @MainActor () -> Void) -> some View {
        task { while (try? await Task.sleep(for: .seconds(seconds))) != nil { await MainActor.run { what() } } }
    }
}

extension Animation {
    static let quick = Animation.timingCurve(0.2, 0.8, 0.2, 1, duration: 0.18)
    static let float = Animation.timingCurve(0.15, 0.84, 0.28, 1, duration: 0.22)
}

// MARK: The mark and the app's tile

/// SuperCI's mark (the menu bar's, `Mark.points`) as a shape filling its frame.
struct MarkShape: Shape {
    func path(in r: CGRect) -> Path {
        var p = Path()
        let s = min(r.width, r.height) / 19
        p.addLines(Mark.points.map { CGPoint(x: r.midX + ($0.x - 12) * s, y: r.midY + ($0.y - 12) * s) })
        p.closeSubpath()
        return p
    }
}

/// The app's icon: the white mark on a blue rounded tile.
struct AppTile: View {
    var size: CGFloat = 36
    var body: some View {
        RoundedRectangle(cornerRadius: size * 0.254, style: .continuous)
            .fill(LinearGradient(colors: [Color(red: 0.26, green: 0.52, blue: 1), Color(red: 0.05, green: 0.33, blue: 1)], startPoint: .top, endPoint: .bottom))
            .overlay(MarkShape().fill(.white).padding(size * 0.15))
            .overlay(RoundedRectangle(cornerRadius: size * 0.254, style: .continuous).strokeBorder(.white.opacity(0.18), lineWidth: 0.5))
            .frame(width: size, height: size)
            .shadow(color: superBlue.opacity(0.35), radius: size * 0.12, y: size * 0.04)
    }
}

/// A control plane's provider as a small tile: SuperCI Cloud, AWS, Cloudflare, Modal, or a server.
struct ProviderTile: View {
    let provider: String?
    var size: CGFloat = 22
    var body: some View {
        let r = RoundedRectangle(cornerRadius: size * 0.26, style: .continuous)
        Group {
            switch provider {
            case "superci.dev": AppTile(size: size)
            case "AWS":
                r.fill(Color(red: 0.14, green: 0.18, blue: 0.24)).overlay(VStack(spacing: -size * 0.1) {
                    Text("aws").font(.system(size: size * 0.36, weight: .heavy)).foregroundStyle(.white)
                    Capsule().fill(Color.orange).frame(width: size * 0.42, height: size * 0.06)
                })
            case "Cloudflare":
                r.fill(Color.orange.opacity(0.16)).overlay(Image(systemName: "cloud.fill").font(.system(size: size * 0.46)).foregroundStyle(.orange))
            case "Modal":
                r.fill(Color.green.opacity(0.16)).overlay(Image(systemName: "square.stack.3d.up.fill").font(.system(size: size * 0.44)).foregroundStyle(.green))
            default:
                r.fill(Color.selection).overlay(Image(systemName: "server.rack").font(.system(size: size * 0.44)).foregroundStyle(.secondary))
            }
        }.frame(width: size, height: size)
    }
}

// MARK: The notebook and its dots

/// SVG path data (M L H V Q T Z, absolute and relative) as a path: enough for the notebook's drawing.
func svgPath(_ d: String) -> Path {
    var p = Path()
    var nums: [CGFloat] = [], cmd: Character = "M"
    var cur = CGPoint.zero, start = CGPoint.zero, ctrl: CGPoint?
    var tokens: [Any] = []
    var n = ""
    func flush() { if !n.isEmpty { tokens.append(CGFloat(Double(n) ?? 0)); n = "" } }
    for c in d {
        if c.isLetter { flush(); tokens.append(c) }
        else if c == "-" { flush(); n = "-" }
        else if c == " " || c == "," { flush() }
        else if c == ".", n.contains(".") { flush(); n = "." }
        else { n.append(c) }
    }
    flush()
    func run() {
        let rel = cmd.isLowercase
        func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: (rel ? cur.x : 0) + x, y: (rel ? cur.y : 0) + y) }
        switch cmd.uppercased() {
        case "M", "L":
            var first = cmd.uppercased() == "M"
            while nums.count >= 2 {
                let pt = at(nums[0], nums[1]); nums.removeFirst(2)
                if first { p.move(to: pt); start = pt; first = false } else { p.addLine(to: pt) }
                cur = pt; ctrl = nil
            }
        case "H": while let x = nums.first { nums.removeFirst(); cur = CGPoint(x: (rel ? cur.x : 0) + x, y: cur.y); p.addLine(to: cur); ctrl = nil }
        case "V": while let y = nums.first { nums.removeFirst(); cur = CGPoint(x: cur.x, y: (rel ? cur.y : 0) + y); p.addLine(to: cur); ctrl = nil }
        case "Q":
            while nums.count >= 4 {
                let c1 = at(nums[0], nums[1]), pt = at(nums[2], nums[3]); nums.removeFirst(4)
                p.addQuadCurve(to: pt, control: c1); ctrl = c1; cur = pt
            }
        case "T":
            while nums.count >= 2 {
                let c1 = ctrl.map { CGPoint(x: 2 * cur.x - $0.x, y: 2 * cur.y - $0.y) } ?? cur
                let pt = at(nums[0], nums[1]); nums.removeFirst(2)
                p.addQuadCurve(to: pt, control: c1); ctrl = c1; cur = pt
            }
        case "Z": p.closeSubpath(); cur = start; ctrl = nil
        default: nums.removeAll()
        }
    }
    for t in tokens {
        if let c = t as? Character { run(); cmd = c; if c == "Z" || c == "z" { run() } } else if let v = t as? CGFloat { nums.append(v) }
    }
    run()
    return p
}

/// The design's notebook (an original drawing, 200 × 116): a laptop whose screen shows SuperCI's blue folds.
struct Notebook: View {
    private static func hex(_ h: UInt32) -> Color { Color(red: Double(h >> 16 & 255) / 255, green: Double(h >> 8 & 255) / 255, blue: Double(h & 255) / 255) }
    private static func stops(_ s: [(Double, UInt32)]) -> Gradient { Gradient(stops: s.map { .init(color: hex($0.1), location: $0.0) }) }
    private static let frame = stops([(0, 0x98999F), (0.44, 0x5A5C64), (0.97, 0x262732)])
    private static let casing = stops([(0, 0x30313A), (0.016, 0xB6B5BA), (0.08, 0x54545C), (0.48, 0x93949E), (0.94, 0x595961), (0.99, 0xC5C6CF), (1, 0x27272C)])
    private static let fold = stops([(0, 0x092169), (0.4, 0x1843ED), (0.58, 0x155AFF), (0.85, 0x001C8E), (1, 0x040829)])
    private static let sky = stops([(0, 0x020416), (0.55, 0x092286), (1, 0x05071F)])

    var body: some View {
        Canvas { c, size in
            let k = min(size.width / 200, size.height / 116)
            c.translateBy(x: (size.width - 200 * k) / 2, y: (size.height - 116 * k) / 2)
            c.scaleBy(x: k, y: k)
            func lin(_ g: Gradient, _ p: Path, _ x2: CGFloat, _ y2: CGFloat) -> GraphicsContext.Shading {
                let b = p.boundingRect
                return .linearGradient(g, startPoint: b.origin, endPoint: CGPoint(x: b.minX + b.width * x2, y: b.minY + b.height * y2))
            }
            c.fill(Path(ellipseIn: CGRect(x: 14, y: 106, width: 172, height: 6)), with: .color(.black.opacity(0.55)))
            let body = Path(roundedRect: CGRect(x: 23.5, y: 7, width: 153, height: 98), cornerRadius: 7)
            c.fill(body, with: .color(Notebook.hex(0x090A0D)))
            c.stroke(body, with: lin(Notebook.frame, body, 0.14, 1), lineWidth: 1.5)
            var screen = c
            screen.clip(to: Path(roundedRect: CGRect(x: 28, y: 12, width: 144, height: 89), cornerRadius: 4))
            for (d, g, x2, y2) in [("M28 12h144v91H28z", Notebook.sky, 0.7, 1.0), ("M22 18Q73 75 119 27Q155 -5 180 5V110H22Z", Notebook.fold, 0.28, 0.84),
                                  ("M25 40Q69 19 123 61T181 54V111H25Z", Notebook.sky, 0.7, 1.0), ("M20 70Q78 116 127 63T184 46V111H20Z", Notebook.fold, 0.28, 0.84),
                                  ("M22 106Q85 56 135 83T180 52V118H22Z", Notebook.sky, 0.7, 1.0), ("M16 87Q50 56 99 90T181 94V108H16Z", Notebook.fold, 0.28, 0.84)] {
                let p = svgPath(d)
                screen.fill(p, with: lin(g, p, x2, y2))
            }
            screen.fill(svgPath("M88 11h24v4q0 2-2 2H90q-2 0-2-2z"), with: .color(Notebook.hex(0x08090E)))
            let base = svgPath("M8 104h184v2q-2 4-9 4H17q-7 0-9-4z")
            c.fill(base, with: lin(Notebook.casing, base, 1, 0))
            c.fill(svgPath("M83 104h34l-2 2H85z"), with: .color(Notebook.hex(0x41414B)))
            var top = Path(); top.move(to: CGPoint(x: 9, y: 104)); top.addLine(to: CGPoint(x: 191, y: 104))
            c.stroke(top, with: .color(Notebook.hex(0xB6B6BB)), lineWidth: 0.6)
        }
        .accessibilityHidden(true)
    }
}

/// A field of small blue dots, fading out to the left: the hero cards' backdrop.
struct DotField: View {
    var body: some View {
        Canvas { c, size in
            let step: CGFloat = 9
            var y: CGFloat = 4
            while y < size.height {
                var x: CGFloat = 4
                while x < size.width {
                    let a = pow(max(0, x / size.width - 0.25) / 0.75, 1.6)
                    if a > 0.02 { c.fill(Path(ellipseIn: CGRect(x: x, y: y, width: 1.6, height: 1.6)), with: .color(superBlue.opacity(0.55 * a))) }
                    x += step
                }
                y += step
            }
        }
        .accessibilityHidden(true)
    }
}

// MARK: Cards, rows and controls

/// A rounded card of rows, as the design's grouped preferences.
struct Card<Content: View>: View {
    var padding: CGFloat = 14
    @ViewBuilder let content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .padding(.horizontal, padding).padding(.vertical, padding - 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.line, lineWidth: 1))
    }
}

/// A section's title, with something on its right.
struct SectionHead<Trailing: View>: View {
    let title: String
    @ViewBuilder var trailing: Trailing
    var body: some View {
        HStack { Text(title).font(.inter(14, .semibold)); Spacer(); trailing }
            .padding(.top, 18).padding(.bottom, 8)
    }
}
extension SectionHead where Trailing == EmptyView {
    init(_ title: String) { self.title = title; trailing = EmptyView() }
}

/// A row's title and what it says beneath.
struct RowText: View {
    let title: String
    var sub: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).font(.inter(13, .semibold))
            if let sub { Text(sub).font(.inter(11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
    }
}

/// The design's buttons: a quiet bordered one, or the blue one.
struct SoftButton: ButtonStyle {
    var primary = false
    var wide = false
    func makeBody(configuration c: Configuration) -> some View {
        c.label
            .font(.inter(12.5, primary ? .semibold : .medium))
            .padding(.horizontal, 11).frame(height: 27).frame(maxWidth: wide ? .infinity : nil)
            .foregroundStyle(primary ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(primary ? AnyShapeStyle(superBlue.opacity(c.isPressed ? 0.85 : 1)) : AnyShapeStyle(Color.selection.opacity(c.isPressed ? 1.6 : 1))))
            .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(primary ? Color.white.opacity(0.15) : Color.line, lineWidth: 1))
            .scaleEffect(c.isPressed ? 0.963 : 1)
            .animation(.easeOut(duration: 0.065), value: c.isPressed)
            .contentShape(Rectangle())
    }
}

/// A link-like row action: an icon and words, quiet until hovered.
struct QuietButton: ButtonStyle {
    func makeBody(configuration c: Configuration) -> some View {
        c.label.font(.inter(12.5)).foregroundStyle(.secondary).opacity(c.isPressed ? 0.6 : 1).contentShape(Rectangle())
    }
}

/// A used-of-all bar, in blue, growing to its value.
struct Meter: View {
    let name: String
    let used: Int
    let all: Int
    var unit = ""
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(name).font(.inter(12))
                Spacer()
                (Text("\(used)").fontWeight(.bold) + Text(" / \(all)\(unit)").foregroundColor(.secondary)).font(.inter(12)).monospacedDigit()
            }
            GeometryReader { g in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color.track)
                    Capsule().fill(superBlue).frame(width: all > 0 ? g.size.width * min(1, CGFloat(used) / CGFloat(all)) : 0)
                }
            }.frame(height: 4)
        }
        .animation(.quick, value: used)
    }
}

/// An image being made: what it does and, when the host says how far it is, a bar and its percent (else a spinner).
struct Progress: View {
    let p: ImageProgress
    init(_ p: ImageProgress) { self.p = p }
    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                if p.fraction == nil { Spinner(size: 11) }
                Text(p.words).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 8)
                if let f = p.fraction { Text("\(Int(f * 100))%").monospacedDigit() }
            }.font(.inter(11.5)).foregroundStyle(.secondary)
            if let f = p.fraction {
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Color.track)
                        Capsule().fill(superBlue).frame(width: g.size.width * f)
                    }
                }.frame(height: 4).animation(.quick, value: f)
            }
        }.frame(maxWidth: 320, alignment: .leading)
    }
}

/// A coloured dot, as a state's.
struct Dot: View {
    let color: Color
    var body: some View { Circle().fill(color).frame(width: 7, height: 7) }
}

/// A running thing's turning ring, in blue.
struct Spinner: View {
    var size: CGFloat = 14
    @Environment(\.accessibilityReduceMotion) private var still
    @Kept private var turned = false
    var body: some View {
        Circle().trim(from: 0.08, to: 0.78)
            .stroke(superBlue, style: StrokeStyle(lineWidth: size * 0.15, lineCap: .round, dash: [size * 0.12, size * 0.2]))
            .frame(width: size, height: size)
            .rotationEffect(.degrees(turned ? 360 : 0))
            .onAppear { if !still { withAnimation(.linear(duration: 1).repeatForever(autoreverses: false)) { turned = true } } }
            .accessibilityLabel("Running")
    }
}

/// A finished job's mark: passed, failed, cancelled or unknown, in its colour.
struct ResultMark: View {
    let result: RecentJob.Result
    var body: some View { Image(systemName: result.icon).font(.system(size: 13)).foregroundStyle(result.color) }
}

// MARK: Words

/// Seconds as the dashboard says them: 49s, 1m 52s.
func took(_ s: Int) -> String {
    s < 60 ? "\(s)s" : s < 3600 ? "\(s / 60)m \(String(format: "%02d", s % 60))s" : "\(s / 3600)h \(String(format: "%02d", s % 3600 / 60))m"
}

/// A job's time since it started, said as `took`.
func since(_ startedMs: Int, now: Date = Date()) -> String { took(max(0, (Int(now.timeIntervalSince1970 * 1000) - startedMs) / 1000)) }

/// This Mac's model, as its firmware names it (MacBook Pro, Mac mini), else its name in Sharing.
let macModel: String = {
    let entry = IORegistryEntryFromPath(kIOMainPortDefault, "IODeviceTree:/product")
    defer { IOObjectRelease(entry) }
    if entry != 0, let v = IORegistryEntryCreateCFProperty(entry, "product-name" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? Data {
        let name = String(decoding: v.prefix { $0 != 0 }, as: UTF8.self)
        // (Its family alone: "MacBook Pro (14-inch, 2023)" as "MacBook Pro".)
        if let family = name.split(separator: "(").first?.trimmingCharacters(in: .whitespaces), !family.isEmpty { return family }
    }
    return Host.current().localizedName ?? "This Mac"
}()
