import AppKit
import SwiftUI

// The colors of the app, in the window as on cards: the first color of the wallpaper's
// palette for all that is chosen, on, running or a link, one red for what failed, and one
// green for what went well. Whatever else there is to say, a word or a symbol says it.
//
// The accent of the system is another color, and shows wherever this one is not given.

public extension View {
    /// At the root of every window, panel, sheet and popover. Words in it are `.accentText`.
    /// `needsYou` is for what waits for the reader, and the same color while nobody gives another.
    func themeColor(_ color: Color, needsYou: Color? = nil) -> some View {
        cardAccent(color).environment(\.needsYou, needsYou ?? color)
    }

    /// For a button beside others. With the theme color, each would ask for attention.
    func quietButton() -> some View { buttonStyle(.bordered).tint(nil) }

    /// The system's field, whose focus ring has the accent of the system and no other.
    func themeField() -> some View { modifier(ThemeField()) }
}

public extension EnvironmentValues {
    /// Of a question of Computer and the count of those that wait, and of nothing else.
    @Entry var needsYou = Color.accentColor
}

/// Words beside others, and those of an empty field. On glass the secondary color of the system is too near to
/// what is behind it to be read.
public struct QuietText: ShapeStyle {
    public func resolve(in environment: EnvironmentValues) -> Color {
        environment.colorScheme == .dark ? Color(red: 159 / 255, green: 157 / 255, blue: 150 / 255)
            : Color(red: 100 / 255, green: 99 / 255, blue: 94 / 255)
    }
}

public extension ShapeStyle where Self == QuietText {
    static var quiet: QuietText { QuietText() }
}

public extension Color {
    static let failure = Color.red
    static let success = Color.green

    /// Those two are made for symbols. On a light card, small words in them cannot be read.
    var forWords: Color { mix(with: .primary, by: 0.42) }
}

public extension AccentText {
    /// For what takes a color and no style.
    static func color(of accent: Color, isDark: Bool) -> Color {
        var environment = EnvironmentValues()
        environment.colorScheme = isDark ? .dark : .light
        environment.cardAccent = accent
        return Color((AccentText().resolve(in: environment) as? Color ?? .primary).resolve(in: environment))
    }

    /// `r, g, b`, for a web page.
    static func rgb(of accent: Color, isDark: Bool) -> String {
        let color = color(of: accent, isDark: isDark).resolve(in: EnvironmentValues())
        return [color.red, color.green, color.blue].map { "\(Int((min(max($0, 0), 1) * 255).rounded()))" }.joined(separator: ", ")
    }
}

private struct ThemeField: ViewModifier {
    @FocusState private var isFocused: Bool

    func body(content: Content) -> some View {
        content
            .textFieldStyle(.roundedBorder)
            .focused($isFocused)
            .focusEffectDisabled()
            .overlay {
                if isFocused { RoundedRectangle(cornerRadius: 7).inset(by: -1).stroke(.tint, lineWidth: 2.5).allowsHitTesting(false) }
            }
    }
}
