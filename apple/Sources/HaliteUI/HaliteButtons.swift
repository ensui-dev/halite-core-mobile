import SwiftUI

/// The suite's buttons (pattern 1, components §2), in iOS's capsule:
///
///     Button("Get started") { … }.buttonStyle(.halite(.primary))
///
/// Never `.borderedProminent`: it always labels in white, which on the pale dark-theme fills
/// (Vault's #C4DFF3) is unreadable. These use the token pairs instead.
public struct HaliteButtonStyle: ButtonStyle {
    /// The four kinds of button.
    public enum Kind: CaseIterable, Sendable {
        /// The screen's main action: actionPrimary filled, actionPrimaryOn label.
        case primary
        /// Another action: a borderStrong outline, actionPrimary label.
        case secondary
        /// A low-emphasis action: actionPrimary label alone.
        case quiet
        /// A destructive action: danger filled, dangerOn label.
        case danger
    }

    /// How a button of one kind looks in one state.
    struct Look: Equatable {
        var fill: Color?
        var outline: Color?
        var label: Color
    }

    let kind: Kind

    public init(_ kind: Kind) {
        self.kind = kind
    }

    public func makeBody(configuration: Configuration) -> some View {
        Styled(kind: kind, configuration: configuration)
    }

    /// The colours for `kind` in `colors`, pressed or not, enabled or not.
    static func look(_ kind: Kind, _ colors: HaliteColors, pressed: Bool, enabled: Bool) -> Look {
        if !enabled {
            switch kind {
            case .primary, .danger: return Look(fill: colors.borderSubtle, label: colors.textMuted)
            case .secondary: return Look(outline: colors.borderSubtle, label: colors.textMuted)
            case .quiet: return Look(label: colors.textMuted)
            }
        }
        switch kind {
        case .primary: return Look(fill: pressed ? colors.actionPrimaryHover : colors.actionPrimary, label: colors.actionPrimaryOn)
        case .danger: return Look(fill: pressed ? colors.dangerHover : colors.danger, label: colors.dangerOn)
        case .secondary: return Look(fill: pressed ? colors.actionPrimarySubtle : nil, outline: colors.borderStrong, label: colors.actionPrimary)
        case .quiet: return Look(fill: pressed ? colors.actionPrimarySubtle : nil, label: colors.actionPrimary)
        }
    }

    private struct Styled: View {
        let kind: Kind
        let configuration: ButtonStyleConfiguration
        @Environment(\.haliteColors) private var colors
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            let look = HaliteButtonStyle.look(kind, colors, pressed: configuration.isPressed, enabled: enabled)
            configuration.label
                .font(HaliteType.label.weight(kind == .quiet ? .regular : .semibold))
                .foregroundStyle(look.label)
                .padding(.horizontal, 20)
                .frame(minHeight: kind == .quiet ? 44 : 50)
                .background(Capsule().fill(look.fill ?? .clear))
                .overlay(Capsule().strokeBorder(look.outline ?? .clear, lineWidth: 1))
                .contentShape(Capsule())
        }
    }
}

extension ButtonStyle where Self == HaliteButtonStyle {
    /// The suite's button of `kind`: `.buttonStyle(.halite(.primary))`.
    public static func halite(_ kind: HaliteButtonStyle.Kind) -> HaliteButtonStyle { HaliteButtonStyle(kind) }
}
