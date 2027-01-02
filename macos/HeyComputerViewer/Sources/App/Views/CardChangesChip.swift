import SwiftUI
import ViewerCards
import ViewerLook
import ViewerShared

/// That of the composer, measured at once.
struct ComposerHeight: Equatable {
    var whole: CGFloat
    /// What of it is about changes on a card.
    var changes: CGFloat = 0
    /// Without those.
    var plain: CGFloat { whole - changes }
}

/// Where the chip is in the composer, if it is there.
struct CardChangesBounds: PreferenceKey {
    static let defaultValue: Anchor<CGRect>? = nil
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) { value = value ?? nextValue() }
}

/// Says in the composer which changes on a card go along with the message.
struct CardChangesChip: View {
    /// As they will be sent.
    let lines: [String]
    let copy: SharedCopy.Card
    let leave: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isOpen = false
    @State private var linesHeight: CGFloat = 0

    /// Six lines and a half: where one is cut off, there is more to scroll to.
    private static let maxLinesHeight: CGFloat = 91

    private var fade: Animation? { reduceMotion ? nil : .easeOut(duration: 0.15).speed(Motion.speed) }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Button { isOpen.toggle() } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "checklist")
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(.accentText)
                        Text(copy.changesChip(lines.count))
                            .font(.system(size: 11.5, weight: .medium))
                            .monospacedDigit()
                            .lineLimit(1)
                        Image(systemName: "chevron.right")
                            .font(.system(size: 8.5, weight: .bold))
                            .foregroundStyle(.secondary)
                            .rotationEffect(.degrees(isOpen ? 90 : 0))
                            .animation(fade, value: isOpen)
                            .accessibilityHidden(true)
                    }
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityValue(isOpen ? lines.joined(separator: "\n") : "")

                Button(action: leave) {
                    Image(systemName: "xmark")
                        .font(.system(size: 9.5, weight: .bold))
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help(copy.changesRemove)
                .accessibilityLabel(copy.changesRemove)
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 4)
            .background(Color.primary.opacity(colorScheme == .dark ? 0.10 : 0.06))
            .clipShape(Capsule())

            if isOpen {
                ScrollView {
                    Text(lines.joined(separator: "\n"))
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { linesHeight = $0 }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: min(linesHeight, Self.maxLinesHeight))
                .padding(.horizontal, 9)
                .transition(.opacity.animation(fade))
            }
        }
        .transition(.opacity.animation(fade))
    }
}
