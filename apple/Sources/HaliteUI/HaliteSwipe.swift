import SwiftUI

/// What a swipe action does, for its colour (pattern 1's swipe rule).
public enum HaliteSwipeKind: Sendable {
    /// An ordinary action, such as Edit.
    case primary
    /// A destructive one, such as Delete (set it even with `role: .destructive`).
    case danger
}

extension HaliteColors {
    /// The tint for a swipe action. SwiftUI's swipe actions take only a tint and always draw a
    /// white label, so the tint is the strong colour in light themes and the subtle one in dark
    /// themes: white stays readable on both (never the system's grey or destructive red).
    public func swipeTint(_ kind: HaliteSwipeKind, dark: Bool) -> Color {
        switch (kind, dark) {
        case (.primary, false): actionPrimary
        case (.primary, true): actionPrimarySubtle
        case (.danger, false): danger
        case (.danger, true): dangerSubtle
        }
    }
}

extension HaliteMode {
    /// Whether this is one of the dark themes.
    public var isDark: Bool { self == .dark || self == .darkHC }
}

private struct HaliteModeKey: EnvironmentKey {
    static let defaultValue = HaliteMode.light
}

extension EnvironmentValues {
    /// The theme around this view (set by `haliteTheme(_:)`).
    public var haliteMode: HaliteMode {
        get { self[HaliteModeKey.self] }
        set { self[HaliteModeKey.self] = newValue }
    }
}

private struct HaliteSwipeTint: ViewModifier {
    let kind: HaliteSwipeKind
    @Environment(\.haliteColors) private var colors
    @Environment(\.haliteMode) private var mode

    func body(content: Content) -> some View {
        content.tint(colors.swipeTint(kind, dark: mode.isDark))
    }
}

extension View {
    /// Colours a swipe action's button for the current theme: `Button("Edit") { … }
    /// .haliteSwipeTint(.primary)` inside `.swipeActions`.
    public func haliteSwipeTint(_ kind: HaliteSwipeKind) -> some View {
        modifier(HaliteSwipeTint(kind: kind))
    }
}
