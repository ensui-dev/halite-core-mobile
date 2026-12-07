import SwiftUI

private struct HaliteColorsKey: EnvironmentKey {
    static let defaultValue = HaliteColors.of(.id, .light)
}

extension EnvironmentValues {
    /// The colours of the app and theme around this view (set by `haliteTheme(_:)`).
    public var haliteColors: HaliteColors {
        get { self[HaliteColorsKey.self] }
        set { self[HaliteColorsKey.self] = newValue }
    }
}

/// The suite's theme for an app: light or dark from the system unless the app's Appearance
/// setting says otherwise (D3), high contrast from Increase Contrast (D14).
struct HaliteThemeModifier: ViewModifier {
    let app: HaliteApp
    let dark: Bool?
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        let isDark = dark ?? (scheme == .dark)
        let mode = HaliteMode(dark: isDark, highContrast: contrast == .increased)
        let colors = HaliteColors.of(app, mode)
        content
            .environment(\.haliteColors, colors)
            .environment(\.haliteMode, mode)
            .tint(colors.actionPrimary)
            .preferredColorScheme(dark.map { $0 ? .dark : .light })
    }
}

extension View {
    /// Applies the suite's colours for [app]. Pass [dark] for an app's Appearance choice; nil
    /// follows the system.
    public func haliteTheme(_ app: HaliteApp, dark: Bool? = nil) -> some View {
        modifier(HaliteThemeModifier(app: app, dark: dark))
    }
}
