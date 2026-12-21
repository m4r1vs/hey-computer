import SwiftUI
import ViewerShared

public struct MemoryEditorView: View {
    @Bindable var appState: AppState

    @Environment(\.colorScheme) private var colorScheme
    @State private var showReadOnlySources = false

    public init(appState: AppState) {
        self.appState = appState
    }

    private var isDark: Bool { colorScheme == .dark }
    private var accentColor: Color { FlexokiPalette.primaryAccent(for: appState.themeManager) }

    private var snapshot: MemorySnapshot? {
        appState.memorySnapshot
    }

    private var isReadOnlyMode: Bool {
        guard let snap = snapshot else { return false }
        return snap.targetFile.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var readOnlyChars: Int {
        snapshot?.readOnly.reduce(0) { $0 + $1.chars } ?? 0
    }

    private var liveTargetChars: Int {
        appState.memoryDraft.count
    }

    private var liveCombinedChars: Int {
        readOnlyChars + liveTargetChars
    }

    public var body: some View {
        VStack(spacing: 0) {
            headerBar

            Divider().opacity(0.45)

            if let snap = snapshot {
                VStack(alignment: .leading, spacing: 14) {
                    budgetBar(snap)

                    if isReadOnlyMode {
                        HStack(spacing: 8) {
                            Image(systemName: "lock.fill")
                                .font(.system(size: 12))
                            Text("Read-only mode: no writable memory file is configured in config.toml.")
                                .font(.system(size: 12.5))
                        }
                        .foregroundStyle(FlexokiPalette.semanticOrange(isDark: isDark))
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(FlexokiPalette.semanticOrange(isDark: isDark).opacity(isDark ? 0.14 : 0.08))
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }

                    if !snap.readOnly.isEmpty {
                        DisclosureGroup(isExpanded: $showReadOnlySources) {
                            VStack(alignment: .leading, spacing: 8) {
                                ForEach(snap.readOnly) { file in
                                    VStack(alignment: .leading, spacing: 4) {
                                        HStack {
                                            Image(systemName: "lock.doc")
                                                .font(.system(size: 11))
                                                .foregroundStyle(.secondary)
                                            Text(file.path)
                                                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                                                .foregroundStyle(.secondary)
                                                .lineLimit(1)
                                            Spacer()
                                            Text("\(file.chars.formatted()) chars")
                                                .font(.system(size: 10.5, design: .monospaced))
                                                .foregroundStyle(.tertiary)
                                        }

                                        ScrollView {
                                            Text(file.content)
                                                .font(.system(size: 12, design: .monospaced))
                                                .foregroundStyle(.secondary)
                                                .textSelection(.enabled)
                                                .frame(maxWidth: .infinity, alignment: .leading)
                                        }
                                        .frame(maxHeight: 110)
                                        .padding(8)
                                        .background(Color.primary.opacity(isDark ? 0.05 : 0.03))
                                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                                    }
                                }
                            }
                            .padding(.top, 6)
                        } label: {
                            Text("Read-Only Memory Files (\(snap.readOnly.count) · \(readOnlyChars.formatted()) chars)")
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(.secondary)
                        }
                    }

                    TextEditor(text: $appState.memoryDraft)
                        .font(.system(size: 13.5, design: .monospaced))
                        .disabled(isReadOnlyMode)
                        .scrollContentBackground(.hidden)
                        .padding(14)
                        .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.88))
                        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                        .overlay(
                            RoundedRectangle(cornerRadius: 14, style: .continuous)
                                .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                        )
                        .onChange(of: appState.memoryDraft) { _, newValue in
                            appState.memoryDirty = (newValue != snap.targetContent)
                        }
                }
                .padding(20)
            } else {
                VStack(spacing: 12) {
                    ProgressView()
                    Text("Loading durable memory…")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(FlexokiPalette.paperBackground(isDark: isDark).opacity(0.65))
        .task {
            if appState.memorySnapshot == nil {
                await appState.loadMemory()
            }
        }
    }

    private var headerBar: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 8) {
                    Text("Durable Memory")
                        .font(.system(size: 20, weight: .bold))
                    if appState.memoryDirty {
                        Text("Unsaved")
                            .font(.system(size: 10.5, weight: .semibold))
                            .foregroundStyle(FlexokiPalette.semanticOrange(isDark: isDark))
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(FlexokiPalette.semanticOrange(isDark: isDark).opacity(isDark ? 0.16 : 0.11))
                            .clipShape(Capsule())
                    }
                }
                if let target = snapshot?.targetFile, !target.isEmpty {
                    Text(target)
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }

            Spacer()

            Button {
                Task { await appState.loadMemory() }
            } label: {
                Label("Reload", systemImage: "arrow.clockwise")
                    .font(.system(size: 12, weight: .medium))
            }
            .buttonStyle(.bordered)
            .controlSize(.small)

            Button {
                Task { await appState.saveMemory() }
            } label: {
                Label("Save", systemImage: "checkmark")
                    .font(.system(size: 12, weight: .semibold))
            }
            .buttonStyle(.borderedProminent)
            .tint(accentColor)
            .controlSize(.small)
            .disabled(isReadOnlyMode || !appState.memoryDirty)
            .keyboardShortcut("s", modifiers: .command)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }

    private func budgetBar(_ snap: MemorySnapshot) -> some View {
        let maxCombined = max(1, snap.maxChars)
        let combinedFraction = min(1.0, Double(liveCombinedChars) / Double(maxCombined))
        let combinedOver = liveCombinedChars > snap.maxChars && snap.maxChars > 0

        let maxTarget = max(1, snap.targetMaxChars > 0 ? snap.targetMaxChars : snap.maxChars)
        let targetFraction = min(1.0, Double(liveTargetChars) / Double(maxTarget))
        let targetOver = liveTargetChars > snap.targetMaxChars && snap.targetMaxChars > 0

        return HStack(spacing: 18) {
            budgetMeter(
                label: "Combined Budget",
                used: liveCombinedChars,
                maxVal: snap.maxChars,
                fraction: combinedFraction,
                isOver: combinedOver
            )

            if snap.targetMaxChars > 0 {
                Divider().frame(height: 28)
                budgetMeter(
                    label: "Target File",
                    used: liveTargetChars,
                    maxVal: snap.targetMaxChars,
                    fraction: targetFraction,
                    isOver: targetOver
                )
            }
        }
        .padding(12)
        .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.78))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
        )
    }

    private func budgetMeter(
        label: String,
        used: Int,
        maxVal: Int,
        fraction: Double,
        isOver: Bool
    ) -> some View {
        let color: Color = isOver || fraction > 0.95
            ? FlexokiPalette.semanticRed(isDark: isDark)
            : (fraction > 0.80 ? FlexokiPalette.semanticOrange(isDark: isDark) : accentColor)

        return VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(label)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                Text("\(used.formatted()) / \(maxVal.formatted()) chars")
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(isOver ? color : .primary)
            }

            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(Color.primary.opacity(isDark ? 0.12 : 0.08))
                    Capsule()
                        .fill(color)
                        .frame(width: max(4, geo.size.width * fraction))
                }
            }
            .frame(height: 6)
        }
        .frame(maxWidth: .infinity)
    }
}
