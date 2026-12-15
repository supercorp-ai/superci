// SuperCI's mark (four broad petals: the outline superci.dev and the dashboard draw, `mark_path!` in
// crates/core/src/page.rs) as the menu bar's icon, drawn as a template so it takes the menu bar's colour.
import AppKit

enum Mark {
    /// What the icon says: not in a CI (dashed), being approved (faint), on and idle (outlined), running jobs (filled),
    /// paused (filled, faint), or something to look at (a dot cut out at its corner).
    enum Look { case out, joining, idle, running, paused, attention }

    /// The mark's outline in its 24 × 24 box (`mark_path!`: straight lines only).
    static let points: [CGPoint] =
        "M4.31 12.77L4.58 12.25L4.56 11.66L4.40 11.34L3.58 10.29L3.10 9.39L2.72 8.33L2.51 7.12L2.51 5.99L2.69 4.85L3.16 3.56L3.52 3.18L4.53 2.79L5.54 2.56L6.65 2.48L7.69 2.58L8.65 2.81L9.52 3.15L10.48 3.71L11.42 4.45L11.97 4.61L12.56 4.46L13.62 3.64L14.61 3.10L15.56 2.75L16.65 2.53L17.89 2.50L19.04 2.67L20.42 3.15L20.82 3.52L21.21 4.53L21.44 5.54L21.52 6.65L21.42 7.69L21.19 8.65L20.85 9.52L20.29 10.48L19.55 11.42L19.39 11.97L19.54 12.56L20.36 13.62L20.90 14.61L21.28 15.65L21.47 16.65L21.51 17.81L21.33 19.04L20.85 20.42L20.48 20.82L19.47 21.21L18.46 21.44L17.35 21.52L16.31 21.42L15.35 21.19L14.50 20.86L13.60 20.34L12.58 19.55L11.99 19.39L11.42 19.55L10.40 20.34L9.50 20.86L8.57 21.21L7.69 21.42L6.65 21.52L5.54 21.44L4.53 21.21L3.56 20.84L3.16 20.44L2.69 19.15L2.51 18.01L2.52 16.79L2.72 15.67L3.10 14.61L3.64 13.62L4.31 12.77Z"
            .split(whereSeparator: { "MLZ".contains($0) }).compactMap { p -> CGPoint? in
                let xy = p.split(separator: " ").compactMap { Double($0) }
                return xy.count == 2 ? CGPoint(x: xy[0], y: xy[1]) : nil
            }

    /// The icon for a look, `size` points square.
    static func image(_ look: Look, size: CGFloat = 18) -> NSImage {
        let image = NSImage(size: NSSize(width: size, height: size), flipped: true) { _ in
            guard let cg = NSGraphicsContext.current?.cgContext else { return false }
            // (The mark, 2.5 to 21.5 in its box, 16 of the 18 points: centred.)
            let scale = size * 16 / 18 / 19
            let path = CGMutablePath()
            path.addLines(between: points.map { CGPoint(x: size / 2 + ($0.x - 12) * scale, y: size / 2 + ($0.y - 12) * scale) })
            path.closeSubpath()
            cg.setFillColor(NSColor.black.cgColor)
            cg.setStrokeColor(NSColor.black.cgColor)
            cg.setLineWidth(1.4)
            cg.setLineJoin(.round)
            cg.addPath(path)
            switch look {
            case .out: cg.setLineDash(phase: 0, lengths: [2.2, 1.8]); cg.strokePath()
            case .joining: cg.setAlpha(0.45); cg.strokePath()
            case .idle: cg.strokePath()
            case .running: cg.fillPath()
            case .paused: cg.setAlpha(0.35); cg.fillPath()
            case .attention:
                cg.strokePath()
                // (A dot at its lower right, the mark cut away around it.)
                let dot = CGRect(x: size - 7.5, y: size - 7.5, width: 7.5, height: 7.5)
                cg.setBlendMode(.clear)
                cg.fillEllipse(in: dot.insetBy(dx: -1.2, dy: -1.2))
                cg.setBlendMode(.normal)
                cg.fillEllipse(in: dot)
            }
            return true
        }
        image.isTemplate = true
        image.accessibilityDescription = "SuperCI"
        return image
    }
}
