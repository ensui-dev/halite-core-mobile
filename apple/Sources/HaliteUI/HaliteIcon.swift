import SwiftUI

/// One of the suite's in-app icons (design D19: Phosphor, the one icon set on every platform),
/// on Phosphor's 256 grid. The paths come from `scripts/gen-icons.py` as absolute
/// move/line/cubic/close commands ("M x y", "L x y", "C x1 y1 x2 y2 x y", "Z").
public struct HaliteIcon: Hashable, Sendable {
    /// One filled path and its fill rule.
    public struct Path: Hashable, Sendable {
        public let evenOdd: Bool
        let commands: String

        init(evenOdd: Bool, _ commands: String) {
            self.evenOdd = evenOdd
            self.commands = commands
        }
    }

    /// The icon's name, as on Android (`ArrowLeft`, `CheckCircleFill`).
    public let name: String
    /// Whether it turns round in right-to-left layouts (only directional icons, like Back).
    public let mirrored: Bool
    public let paths: [Path]

    init(_ name: String, mirrored: Bool, _ paths: [Path]) {
        self.name = name
        self.mirrored = mirrored
        self.paths = paths
    }
}

/// The shape of one of an icon's paths, scaled from the 256 grid to the frame.
struct HaliteIconShape: Shape {
    let path: HaliteIcon.Path

    func path(in rect: CGRect) -> SwiftUI.Path {
        let s = min(rect.width, rect.height) / 256
        let ox = rect.minX + (rect.width - 256 * s) / 2
        let oy = rect.minY + (rect.height - 256 * s) / 2
        return HaliteIconShape.parse(path.commands) { CGPoint(x: ox + $0 * s, y: oy + $1 * s) }
    }

    /// Reads the generator's commands. Anything else is a generator bug: it fails loudly in
    /// debug builds and draws nothing more of that path in release.
    static func parse(_ commands: String, _ point: (CGFloat, CGFloat) -> CGPoint) -> SwiftUI.Path {
        var p = SwiftUI.Path()
        var tokens = commands.split(separator: " ")[...]
        func next() -> CGFloat? {
            guard let t = tokens.popFirst(), let v = Double(t) else { return nil }
            return CGFloat(v)
        }
        while let op = tokens.popFirst() {
            switch op {
            case "M":
                guard let x = next(), let y = next() else { assertionFailure("M needs 2 numbers"); return p }
                p.move(to: point(x, y))
            case "L":
                guard let x = next(), let y = next() else { assertionFailure("L needs 2 numbers"); return p }
                p.addLine(to: point(x, y))
            case "C":
                guard let x1 = next(), let y1 = next(), let x2 = next(), let y2 = next(), let x = next(), let y = next() else {
                    assertionFailure("C needs 6 numbers"); return p
                }
                p.addCurve(to: point(x, y), control1: point(x1, y1), control2: point(x2, y2))
            case "Z":
                p.closeSubpath()
            default:
                assertionFailure("unknown command \(op)")
                return p
            }
        }
        return p
    }
}

/// Draws a [HaliteIcon] in the foreground style, 24 pt by default and growing with Dynamic Type
/// (D20). Without a label it's decorative and hidden from VoiceOver; with one, VoiceOver reads it.
public struct HaliteIconView: View {
    let icon: HaliteIcon
    let label: String?
    @ScaledMetric private var size: CGFloat

    public init(_ icon: HaliteIcon, label: String? = nil, size: CGFloat = 24) {
        self.icon = icon
        self.label = label
        _size = ScaledMetric(wrappedValue: size, relativeTo: .body)
    }

    public var body: some View {
        ZStack {
            ForEach(Array(icon.paths.enumerated()), id: \.offset) { _, p in
                HaliteIconShape(path: p).fill(.foreground, style: FillStyle(eoFill: p.evenOdd))
            }
        }
        .frame(width: size, height: size)
        .flipsForRightToLeftLayoutDirection(icon.mirrored)
        .accessibilityHidden(label == nil)
        .accessibilityLabel(label ?? "")
    }
}
