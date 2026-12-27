import SwiftUI

// MARK: - Flexoki & Accent Palette Helpers

enum FlexokiPalette {
    static func color(hex: String, fallback: Color = .accentColor) -> Color {
        let cleaned = hex.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "#"))
        guard cleaned.count == 6, let value = UInt64(cleaned, radix: 16) else {
            return fallback
        }
        let r = Double((value >> 16) & 0xFF) / 255.0
        let g = Double((value >> 8) & 0xFF) / 255.0
        let b = Double(value & 0xFF) / 255.0
        return Color(red: r, green: g, blue: b)
    }

    @MainActor
    static func primaryAccent(for themeManager: ThemeManager) -> Color {
        color(hex: themeManager.effectivePalette.primaryHex, fallback: .accentColor)
    }

    @MainActor
    static func secondaryAccent(for themeManager: ThemeManager) -> Color {
        color(hex: themeManager.effectivePalette.secondaryHex, fallback: .teal)
    }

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

    static let red = Color(red: 175 / 255, green: 48 / 255, blue: 41 / 255)
    static let redDark = Color(red: 209 / 255, green: 77 / 255, blue: 65 / 255)
    static let orange = Color(red: 188 / 255, green: 82 / 255, blue: 21 / 255)
    static let orangeDark = Color(red: 218 / 255, green: 112 / 255, blue: 44 / 255)
    static let yellow = Color(red: 173 / 255, green: 131 / 255, blue: 1 / 255)
    static let yellowDark = Color(red: 208 / 255, green: 162 / 255, blue: 21 / 255)
    static let green = Color(red: 102 / 255, green: 128 / 255, blue: 11 / 255)
    static let greenDark = Color(red: 135 / 255, green: 154 / 255, blue: 57 / 255)
    static let cyan = Color(red: 36 / 255, green: 131 / 255, blue: 123 / 255)
    static let cyanDark = Color(red: 58 / 255, green: 169 / 255, blue: 159 / 255)
    static let blue = Color(red: 32 / 255, green: 94 / 255, blue: 166 / 255)
    static let blueDark = Color(red: 67 / 255, green: 133 / 255, blue: 190 / 255)
    static let purple = Color(red: 94 / 255, green: 64 / 255, blue: 157 / 255)
    static let purpleDark = Color(red: 139 / 255, green: 126 / 255, blue: 200 / 255)

    static func semanticGreen(isDark: Bool) -> Color { isDark ? greenDark : green }
    static func semanticOrange(isDark: Bool) -> Color { isDark ? orangeDark : orange }
    static func semanticRed(isDark: Bool) -> Color { isDark ? redDark : red }
    static func semanticCyan(isDark: Bool) -> Color { isDark ? cyanDark : cyan }
    static func semanticBlue(isDark: Bool) -> Color { isDark ? blueDark : blue }
    static func semanticPurple(isDark: Bool) -> Color { isDark ? purpleDark : purple }
    static func semanticYellow(isDark: Bool) -> Color { isDark ? yellowDark : yellow }
}
