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

/// A short word or a name in a capsule. The theme color is for what is on or running, and for the
/// profile. Most have none, or a row of them would be louder than its title.
struct Pill: View {
    enum Tone { case plain, accent, bad }

    let text: String
    var tone = Tone.plain
    var monospaced = false
    var size: CGFloat = 10.5
    /// In front of the word, for a state.
    var hasDot = false
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 5) {
            if hasDot { Circle().frame(width: 7, height: 7) }
            Text(text)
        }
        .font(.system(size: size, weight: .semibold, design: monospaced ? .monospaced : .default))
        .foregroundStyle(ink)
        .lineLimit(1)
        .environment(\.isOnTint, tone == .accent)
        .padding(.horizontal, 7)
        .padding(.vertical, 2)
        .background(fill, in: .capsule)
    }

    private var ink: AnyShapeStyle {
        switch tone {
        case .plain: AnyShapeStyle(.secondary)
        case .accent: AnyShapeStyle(.accentText)
        case .bad: AnyShapeStyle(Color.failure.forWords)
        }
    }

    private var fill: AnyShapeStyle {
        let strength = scheme == .dark ? 0.16 : 0.11
        return switch tone {
        case .plain: AnyShapeStyle(.primary.opacity(scheme == .dark ? 0.08 : 0.05))
        case .accent: AnyShapeStyle(.tint.opacity(strength))
        case .bad: AnyShapeStyle(Color.failure.opacity(strength))
        }
    }
}

/// How much of the room for memory is taken.
struct Budget {
    let used: Int
    let limit: Int

    var fraction: Double { min(1, Double(used) / Double(max(1, limit))) }
    var isOver: Bool { limit > 0 && used > limit }

    var fill: AnyShapeStyle { isOver ? AnyShapeStyle(Color.failure) : AnyShapeStyle(.accentText) }

    /// Beside the numbers when there is little room left.
    @ViewBuilder var sign: some View {
        if isOver || fraction > 0.8 {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 10))
                .foregroundStyle(isOver ? AnyShapeStyle(Color.failure) : AnyShapeStyle(.accentText))
                .help(isOver ? "Over the limit" : "Nearly full")
        }
    }
}
