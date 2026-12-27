import SwiftUI
import ViewerCards

public struct ShortcutsSheetView: View {
    public let accentColor: Color
    public let onClose: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var filterQuery: String = ""

    public init(
        accentColor: Color,
        onClose: @escaping () -> Void
    ) {
        self.accentColor = accentColor
        self.onClose = onClose
    }

    private var isDark: Bool { colorScheme == .dark }

    private var visibleSections: [ViewerShortcutSection] {
        let filtered = ViewerShortcutRegistry.filteredSections(matching: filterQuery)
        if filterQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return filtered.filter { $0.id != "escape" }
        }
        return filtered
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            // Header
            HStack(spacing: 10) {
                Image(systemName: "keyboard")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundStyle(.accentText)
                    .environment(\.isOnTint, true)
                    .frame(width: 34, height: 34)
                    .background(accentColor.opacity(isDark ? 0.18 : 0.12))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

                VStack(alignment: .leading, spacing: 2) {
                    Text("Keyboard Shortcuts")
                        .font(.system(size: 16, weight: .semibold))
                    Text("Vim Normal mode, sidebar navigation, and macOS commands")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                }

                Spacer()

                HStack(spacing: 6) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                    TextField("Filter shortcuts…", text: $filterQuery)
                        .textFieldStyle(.plain)
                        .font(.system(size: 12.5))
                        .frame(width: 155)
                    if !filterQuery.isEmpty {
                        Button {
                            filterQuery = ""
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.system(size: 11.5))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 9)
                .padding(.vertical, 5)
                .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

                Button {
                    onClose()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 26, height: 26)
                        .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
                .help("Close (Esc or ?)")
            }

            // 5-Step Escape Precedence Summary
            if filterQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                escapePrecedenceBanner
            }

            Divider().opacity(0.4)

            // Sections list
            ScrollView {
                if visibleSections.isEmpty {
                    ContentUnavailableView(
                        "No Matching Shortcuts",
                        systemImage: "magnifyingglass",
                        description: Text("No shortcuts match \"\(filterQuery)\".")
                    )
                    .padding(.vertical, 36)
                } else {
                    VStack(alignment: .leading, spacing: 18) {
                        ForEach(visibleSections) { section in
                            VStack(alignment: .leading, spacing: 8) {
                                Text(section.title.uppercased())
                                    .font(.system(size: 10.5, weight: .bold))
                                    .foregroundStyle(.secondary)
                                    .tracking(0.6)

                                VStack(spacing: 0) {
                                    ForEach(Array(section.items.enumerated()), id: \.element.id) { idx, item in
                                        shortcutRow(item)
                                        if idx < section.items.count - 1 {
                                            Divider()
                                                .opacity(0.35)
                                                .padding(.horizontal, 10)
                                        }
                                    }
                                }
                                .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.72))
                                .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 11, style: .continuous)
                                        .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                                )
                            }
                        }
                    }
                    .padding(.trailing, 4)
                }
            }
            .frame(maxHeight: 420)

            // Footer
            HStack {
                HStack(spacing: 6) {
                    keycap("?")
                    Text("or")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.tertiary)
                    keycap("Esc")
                    Text("to close")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                }

                Spacer()

                Button("Done") {
                    onClose()
                }
                .buttonStyle(.borderedProminent)
                .prominentTint()
                .controlSize(.small)
                .keyboardShortcut(.cancelAction)
            }
        }
        .padding(20)
        .frame(width: 640)
        .glassEffect(.regular, in: .rect(cornerRadius: 18))
        .themeColor(accentColor)
    }

    private var escapePrecedenceBanner: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 7) {
                keycap("Esc")
                Text("5-Step Dismiss Precedence")
                    .font(.system(size: 12, weight: .semibold))
                Spacer()
                Text("Never cancels a running stream")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
            }

            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(ViewerShortcutRegistry.escapePrecedenceSteps.enumerated()), id: \.offset) { idx, step in
                    HStack(alignment: .firstTextBaseline, spacing: 7) {
                        Text("\(idx + 1)")
                            .font(.system(size: 10, weight: .bold, design: .monospaced))
                            .foregroundStyle(.accentText)
                            .environment(\.isOnTint, true)
                            .frame(width: 16, height: 16)
                            .background(accentColor.opacity(isDark ? 0.18 : 0.12))
                            .clipShape(Circle())
                        Text(step)
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(accentColor.opacity(isDark ? 0.10 : 0.06))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(accentColor.opacity(isDark ? 0.24 : 0.16), lineWidth: 1)
        )
    }

    private func shortcutRow(_ item: ViewerShortcutItem) -> some View {
        HStack(spacing: 12) {
            HStack(spacing: 4) {
                ForEach(Array(item.keys.enumerated()), id: \.offset) { idx, key in
                    keycap(key)
                    if idx < item.keys.count - 1 {
                        Text("/")
                            .font(.system(size: 10.5))
                            .foregroundStyle(.tertiary)
                    }
                }
            }
            .frame(minWidth: 148, alignment: .leading)

            Text(item.description)
                .font(.system(size: 12.5))
                .foregroundStyle(.primary)
                .frame(maxWidth: .infinity, alignment: .leading)

            if let platform = item.platforms, !platform.isEmpty {
                Text(platform)
                    .font(.system(size: 10, weight: .medium))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
                    .clipShape(Capsule())
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
    }

    private func keycap(_ label: String) -> some View {
        Text(label)
            .font(.system(size: 11, weight: .semibold, design: .monospaced))
            .foregroundStyle(.primary)
            .padding(.horizontal, 6.5)
            .padding(.vertical, 2.5)
            .background(Color.primary.opacity(isDark ? 0.12 : 0.07))
            .clipShape(RoundedRectangle(cornerRadius: 5.5, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 5.5, style: .continuous)
                    .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 0.75)
            )
    }
}
