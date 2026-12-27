import SwiftUI
import ViewerCards

public struct ExportSheetView: View {
    public let documentTitle: String
    public let hasExportableContent: Bool
    public let accentColor: Color
    public let onSelectFormat: (String) -> Void
    public let onClose: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var hoveredFormat: String?

    private struct ExportOption: Identifiable {
        let id: String
        let format: String
        let title: String
        let subtitle: String
        let icon: String
        let keyHint: String
        let altHint: String
    }

    private let options: [ExportOption] = [
        ExportOption(
            id: "md",
            format: "md",
            title: "Markdown (.md)",
            subtitle: "Clean editorial Markdown source",
            icon: "doc.plaintext",
            keyHint: "1",
            altHint: "m"
        ),
        ExportOption(
            id: "txt",
            format: "txt",
            title: "Plain Text (.txt)",
            subtitle: "Stripped plain text without formatting",
            icon: "text.alignleft",
            keyHint: "2",
            altHint: "t"
        ),
        ExportOption(
            id: "html",
            format: "html",
            title: "HTML (.html)",
            subtitle: "Self-contained styled web page",
            icon: "chevron.left.forwardslash.chevron.right",
            keyHint: "3",
            altHint: "h"
        ),
        ExportOption(
            id: "pdf",
            format: "pdf",
            title: "PDF (.pdf)",
            subtitle: "Publication-grade print PDF",
            icon: "doc.richtext",
            keyHint: "4",
            altHint: "p"
        ),
    ]

    public init(
        documentTitle: String,
        hasExportableContent: Bool,
        accentColor: Color,
        onSelectFormat: @escaping (String) -> Void,
        onClose: @escaping () -> Void
    ) {
        self.documentTitle = documentTitle
        self.hasExportableContent = hasExportableContent
        self.accentColor = accentColor
        self.onSelectFormat = onSelectFormat
        self.onClose = onClose
    }

    private var isDark: Bool { colorScheme == .dark }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                Image(systemName: "square.and.arrow.up")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(.accentText)
                    .environment(\.isOnTint, true)
                    .frame(width: 34, height: 34)
                    .background(accentColor.opacity(isDark ? 0.18 : 0.12))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

                VStack(alignment: .leading, spacing: 2) {
                    Text("Export")
                        .font(.system(size: 15.5, weight: .semibold))
                    Text(documentTitle.isEmpty ? "Current Conversation" : documentTitle)
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                Spacer()

                Button {
                    onClose()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 24, height: 24)
                        .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
                .help("Close (Esc)")
            }

            if !hasExportableContent {
                Text("Nothing to export yet — open a conversation or Markdown document first.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.primary.opacity(isDark ? 0.06 : 0.04))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }

            VStack(spacing: 6) {
                ForEach(options) { opt in
                    let isHovered = hoveredFormat == opt.id
                    Button {
                        onSelectFormat(opt.format)
                    } label: {
                        HStack(spacing: 11) {
                            Image(systemName: opt.icon)
                                .font(.system(size: 14, weight: .medium))
                                .foregroundStyle(hasExportableContent ? AnyShapeStyle(.accentText) : AnyShapeStyle(.secondary))
                                .environment(\.isOnTint, true)
                                .frame(width: 26, height: 26)
                                .background(accentColor.opacity(isDark ? 0.14 : 0.09))
                                .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))

                            VStack(alignment: .leading, spacing: 1.5) {
                                Text(opt.title)
                                    .font(.system(size: 13, weight: .semibold))
                                Text(opt.subtitle)
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(.secondary)
                            }

                            Spacer()

                            HStack(spacing: 4) {
                                keycap(opt.keyHint)
                                keycap(opt.altHint)
                            }
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 9)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            isHovered && hasExportableContent
                                ? accentColor.opacity(isDark ? 0.16 : 0.10)
                                : FlexokiPalette.cardSurface(isDark: isDark).opacity(0.76)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 11, style: .continuous)
                                .stroke(
                                    isHovered && hasExportableContent
                                        ? accentColor.opacity(0.45)
                                        : FlexokiPalette.subtleBorder(isDark: isDark),
                                    lineWidth: 1
                                )
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!hasExportableContent)
                    .opacity(hasExportableContent ? 1.0 : 0.55)
                    .onHover { inside in
                        hoveredFormat = inside ? opt.id : (hoveredFormat == opt.id ? nil : hoveredFormat)
                    }
                }
            }

            HStack {
                HStack(spacing: 5) {
                    Text("Press")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                    keycap("1")
                    Text("–")
                        .font(.system(size: 11))
                        .foregroundStyle(.tertiary)
                    keycap("4")
                    Text("or")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                    keycap("Esc")
                }

                Spacer()

                Button("Cancel") {
                    onClose()
                }
                .quietButton()
                .keyboardShortcut(.cancelAction)
            }
        }
        .padding(18)
        .frame(width: 420)
        .glassEffect(.regular, in: .rect(cornerRadius: 18))
        .themeColor(accentColor)
    }

    private func keycap(_ label: String) -> some View {
        Text(label)
            .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
            .foregroundStyle(.secondary)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(Color.primary.opacity(isDark ? 0.10 : 0.06))
            .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 5, style: .continuous)
                    .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 0.75)
            )
    }
}
