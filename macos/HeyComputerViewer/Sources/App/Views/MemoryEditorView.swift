import SwiftUI
import ViewerCards
import ViewerShared

public struct MemoryEditorView: View {
    @Bindable var appState: AppState

    @Environment(\.colorScheme) private var colorScheme
    @State private var showReadOnlySources = false

    public init(appState: AppState) {
        self.appState = appState
    }

    private var isDark: Bool { colorScheme == .dark }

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
                            Text("Read-only mode: no writable memory file is configured.")
                                .font(.system(size: 12.5))
                        }
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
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
                    Text("Loading memory…")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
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
                    Text(appState.copy.sections.memory)
                        .font(.system(size: 20, weight: .bold))
                    if appState.memoryDirty {
                        Pill(text: "Unsaved", tone: .accent)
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
                Label("Refresh", systemImage: "arrow.clockwise")
                    .font(.system(size: 12, weight: .medium))
            }
            .quietButton()
            .controlSize(.small)

            Button {
                Task { await appState.saveMemory() }
            } label: {
                Label("Save", systemImage: "checkmark")
                    .font(.system(size: 12, weight: .semibold))
            }
            .buttonStyle(.borderedProminent)
            .prominentTint()
            .controlSize(.small)
            .disabled(isReadOnlyMode || !appState.memoryDirty)
            .keyboardShortcut("s", modifiers: .command)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }

    private func budgetBar(_ snap: MemorySnapshot) -> some View {
        HStack(spacing: 18) {
            budgetMeter("Combined Budget", Budget(used: liveCombinedChars, limit: snap.maxChars))

            if snap.targetMaxChars > 0 {
                Divider().frame(height: 28)
                budgetMeter("Target File", Budget(used: liveTargetChars, limit: snap.targetMaxChars))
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

    private func budgetMeter(_ label: String, _ budget: Budget) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(label)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                budget.sign
                Text("\(budget.used.formatted()) / \(budget.limit.formatted()) chars")
                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(budget.isOver ? Color.failure.forWords : .primary)
            }

            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(Color.primary.opacity(isDark ? 0.12 : 0.08))
                    Capsule()
                        .fill(budget.fill)
                        .frame(width: max(4, geo.size.width * budget.fraction))
                }
            }
            .frame(height: 6)
        }
        .frame(maxWidth: .infinity)
    }
}
