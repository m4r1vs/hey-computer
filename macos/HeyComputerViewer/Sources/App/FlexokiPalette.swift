import SwiftUI
import ViewerCards

/// The surfaces of the window. Its colors are those of `ThemeColor.swift`.
enum FlexokiPalette {
    /// The background of Ghostty, which reads its colors as Display P3 on macOS.
    static func paperBackground(isDark: Bool) -> Color {
        isDark ? Color(.displayP3, red: 15 / 255, green: 10 / 255, blue: 9 / 255)
               : Color(.displayP3, red: 255 / 255, green: 252 / 255, blue: 240 / 255)
    }

    static func cardSurface(isDark: Bool) -> Color {
        isDark ? Color(red: 28 / 255, green: 27 / 255, blue: 26 / 255)
               : Color(red: 242 / 255, green: 240 / 255, blue: 229 / 255)
    }

    static func subtleBorder(isDark: Bool) -> Color {
        isDark ? Color.white.opacity(0.14) : Color.black.opacity(0.10)
    }
}
