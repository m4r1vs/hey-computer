import SwiftUI
import ViewerCards
import ViewerShared

public struct SnippetConfirmSheet: View {
    public let heading: String
    public let lang: String
    public let preview: String
    public let denied: Bool
    public let deniedReason: String?
    public let turnId: UInt64?
    public let copy: SharedCopy
    public let accentColor: Color
    public let onConfirm: () -> Void
    public let onCancel: () -> Void

    @Environment(\.colorScheme) private var colorScheme

    public init(
        request: SnippetConfirmState,
        heading: String? = nil,
        denied: Bool = false,
        deniedReason: String? = nil,
        copy: SharedCopy,
        accentColor: Color,
        onConfirm: @escaping () -> Void,
        onCancel: @escaping () -> Void
    ) {
        let normalizedLang = request.lang.trimmingCharacters(in: .whitespacesAndNewlines)
        self.lang = normalizedLang.isEmpty ? "sh" : normalizedLang
        self.heading = heading ?? "Run \(self.lang) snippet?"
        self.preview = request.preview.isEmpty ? request.code : request.preview
        self.denied = denied
        self.deniedReason = deniedReason
        self.turnId = request.turnId
        self.copy = copy
        self.accentColor = accentColor
        self.onConfirm = onConfirm
        self.onCancel = onCancel
    }

    public init(
        info: SnippetConfirmInfo,
        copy: SharedCopy,
        accentColor: Color,
        onConfirm: @escaping () -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.heading = info.heading
        self.lang = info.lang.isEmpty ? "sh" : info.lang
        self.preview = info.preview.isEmpty ? info.code : info.preview
        self.denied = info.denied
        self.deniedReason = info.deniedReason
        self.turnId = info.turnId
        self.copy = copy
        self.accentColor = accentColor
        self.onConfirm = onConfirm
        self.onCancel = onCancel
    }

    private var isDark: Bool { colorScheme == .dark }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                Image(systemName: denied ? "exclamationmark.shield.fill" : "terminal.fill")
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(denied ? AnyShapeStyle(Color.failure.forWords) : AnyShapeStyle(.accentText))
                    .environment(\.isOnTint, true)
                    .frame(width: 34, height: 34)
                    .background(
                        (denied ? Color.failure : accentColor)
                            .opacity(isDark ? 0.18 : 0.12)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

                VStack(alignment: .leading, spacing: 2) {
                    Text(heading)
                        .font(.system(size: 15.5, weight: .semibold))
                    HStack(spacing: 6) {
                        Text(lang)
                            .font(.system(size: 11, weight: .semibold, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(.primary.opacity(0.07), in: .capsule)

                        if let tid = turnId, tid > 0 {
                            Text("Turn #\(tid)")
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(.secondary)
                        }
                    }
                }

                Spacer()
            }

            if denied {
                HStack(spacing: 8) {
                    Image(systemName: "hand.raised.fill")
                        .font(.system(size: 12.5))
                    Text(deniedReason ?? "Execution is blocked by safety policy.")
                        .font(.system(size: 12.5, weight: .medium))
                }
                .foregroundStyle(Color.failure.forWords)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.failure.opacity(isDark ? 0.16 : 0.10))
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            } else {
                Text("Review the command carefully before executing it in your local shell environment.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
            }

            ScrollView([.vertical, .horizontal]) {
                Text(preview)
                    .font(.system(size: 12.5, design: .monospaced))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
            }
            .frame(minHeight: 110, maxHeight: 280)
            .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.92))
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
            )

            HStack {
                Spacer()

                Button(copy.action.cancel) {
                    onCancel()
                }
                .quietButton()
                .keyboardShortcut(.cancelAction)

                Button {
                    onConfirm()
                } label: {
                    Label("Run Snippet", systemImage: "play.fill")
                }
                .buttonStyle(.borderedProminent)
                .prominentTint()
                .disabled(denied)
                .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 540)
        .glassEffect(.regular, in: .rect(cornerRadius: 18))
        .themeColor(accentColor)
    }
}
