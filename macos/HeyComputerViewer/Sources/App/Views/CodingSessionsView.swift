import AppKit
import SwiftUI
import ViewerShared

public struct CodingSessionsView: View {
    @Bindable var appState: AppState
    @Binding var selectedSessionId: String?

    @Environment(\.colorScheme) private var colorScheme
    @State private var filterText: String = ""

    public init(
        appState: AppState,
        selectedSessionId: Binding<String?>
    ) {
        self.appState = appState
        self._selectedSessionId = selectedSessionId
    }

    private var isDark: Bool { colorScheme == .dark }
    private var accentColor: Color { FlexokiPalette.primaryAccent(for: appState.themeManager) }

    private var filteredSessions: [CodingSessionItem] {
        let q = filterText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return appState.codingSessions }
        return appState.codingSessions.filter { s in
            s.title.lowercased().contains(q)
                || s.id.lowercased().contains(q)
                || s.cli.lowercased().contains(q)
                || s.cwd.lowercased().contains(q)
                || s.targetHost.lowercased().contains(q)
                || (s.projectSlug?.lowercased().contains(q) ?? false)
                || s.lastSummary.lowercased().contains(q)
        }
    }

    private var runningCount: Int {
        appState.codingSessions.filter {
            let st = $0.status.lowercased()
            return st == "running" || st == "needs_attention" || st == "idle"
        }.count
    }

    public var body: some View {
        VStack(spacing: 0) {
            headerBar

            Divider().opacity(0.45)

            if filteredSessions.isEmpty {
                ContentUnavailableView(
                    appState.codingSessions.isEmpty ? "No Coding Sessions" : "No Matching Sessions",
                    systemImage: "terminal",
                    description: Text(
                        appState.codingSessions.isEmpty
                            ? "Active and recent Claude / Antigravity coding sessions managed by the daemon appear here."
                            : "Try clearing the filter query."
                    )
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 12) {
                            ForEach(filteredSessions) { session in
                                CodingSessionCard(
                                    session: session,
                                    isDark: isDark,
                                    accentColor: accentColor,
                                    isHighlighted: selectedSessionId == session.id,
                                    onAttach: {
                                        Task { await appState.attachCodingInGhostty(sessionId: session.id) }
                                    },
                                    onHandback: { prompt in
                                        Task { await appState.handbackCodingSession(sessionId: session.id, prompt: prompt) }
                                    },
                                    onStop: {
                                        Task { await appState.stopCodingSession(sessionId: session.id) }
                                    },
                                    onOpenTurn: { turnId in
                                        Task { await appState.selectTurn(turnId) }
                                    }
                                )
                                .id(session.id)
                                .onTapGesture {
                                    selectedSessionId = session.id
                                }
                            }
                        }
                        .padding(20)
                        .frame(maxWidth: 920)
                        .frame(maxWidth: .infinity)
                    }
                    .onChange(of: selectedSessionId) { _, targetId in
                        guard let targetId else { return }
                        withAnimation(.easeInOut(duration: 0.2)) {
                            proxy.scrollTo(targetId, anchor: .center)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(FlexokiPalette.paperBackground(isDark: isDark).opacity(0.65))
        .task {
            await appState.loadCodingSessions()
        }
    }

    private var headerBar: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Coding Sessions")
                    .font(.system(size: 20, weight: .bold))
                Text("\(runningCount) live · \(appState.codingSessions.count) total")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }

            Spacer()

            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                TextField("Filter sessions…", text: $filterText)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12.5))
                    .frame(width: 170)
                if !filterText.isEmpty {
                    Button {
                        filterText = ""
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
                Task { await appState.loadCodingSessions() }
            } label: {
                Label("Refresh", systemImage: "arrow.clockwise")
                    .font(.system(size: 12, weight: .medium))
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }
}

// MARK: - Reusable CodingSessionCard

struct CodingSessionCard: View {
    let session: CodingSessionItem
    let isDark: Bool
    let accentColor: Color
    let isHighlighted: Bool
    let onAttach: () -> Void
    let onHandback: (String?) -> Void
    let onStop: () -> Void
    let onOpenTurn: (UInt64) -> Void

    @State private var showHandbackPopover = false
    @State private var handbackPrompt = ""

    private var normalizedStatus: String {
        session.status.lowercased()
    }

    private var isStopped: Bool {
        normalizedStatus == "stopped" || normalizedStatus == "completed" || normalizedStatus == "exited"
    }

    private var statusColor: Color {
        switch normalizedStatus {
        case "running": return FlexokiPalette.semanticGreen(isDark: isDark)
        case "needs_attention": return FlexokiPalette.semanticOrange(isDark: isDark)
        case "idle": return FlexokiPalette.semanticCyan(isDark: isDark)
        case "failed", "error": return FlexokiPalette.semanticRed(isDark: isDark)
        default: return .secondary
        }
    }

    private var statusDisplay: String {
        switch normalizedStatus {
        case "needs_attention": return "Needs Attention"
        default: return session.status.capitalized
        }
    }

    private var displayTitle: String {
        if !session.title.isEmpty { return session.title }
        if !session.cwd.isEmpty { return URL(fileURLWithPath: session.cwd).lastPathComponent }
        return session.id
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 7) {
                        statusBadge

                        if !session.cli.isEmpty {
                            metaBadge(session.cli, color: accentColor, monospaced: true)
                        }

                        if let sandbox = session.sandboxId, !sandbox.isEmpty {
                            metaBadge("sandbox:\(sandbox)", color: FlexokiPalette.semanticPurple(isDark: isDark), monospaced: true)
                        } else {
                            metaBadge("@\(session.targetHost)", color: FlexokiPalette.semanticCyan(isDark: isDark), monospaced: true)
                        }

                        if let slug = session.projectSlug, !slug.isEmpty {
                            metaBadge("[\(slug)]", color: FlexokiPalette.semanticBlue(isDark: isDark), monospaced: true)
                        }

                        if !session.model.isEmpty {
                            Text(session.model)
                                .font(.system(size: 10.5, design: .monospaced))
                                .foregroundStyle(.tertiary)
                                .lineLimit(1)
                        }
                    }

                    Text(displayTitle)
                        .font(.system(size: 14.5, weight: .semibold))
                        .lineLimit(2)

                    if !session.cwd.isEmpty {
                        HStack(spacing: 5) {
                            Image(systemName: "folder")
                                .font(.system(size: 10.5))
                                .foregroundStyle(.tertiary)
                            Text(session.cwd)
                                .font(.system(size: 11.5, design: .monospaced))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                    }
                }

                Spacer(minLength: 8)

                VStack(alignment: .trailing, spacing: 4) {
                    Button {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(session.id, forType: .string)
                    } label: {
                        Text(session.id)
                            .font(.system(size: 10.5, design: .monospaced))
                            .foregroundStyle(.tertiary)
                    }
                    .buttonStyle(.plain)
                    .help("Copy session ID")

                    if session.updatedAtMs > 0 {
                        Text(relativeTimestamp(ms: session.updatedAtMs))
                            .font(.system(size: 10.5))
                            .foregroundStyle(.tertiary)
                    }
                }
            }

            if !session.lastSummary.isEmpty {
                Text(session.lastSummary)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
                    .lineLimit(3)
            }

            if let err = session.lastError, !err.isEmpty {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: 11))
                    Text(err)
                        .font(.system(size: 12))
                        .lineLimit(2)
                }
                .foregroundStyle(FlexokiPalette.semanticRed(isDark: isDark))
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(FlexokiPalette.semanticRed(isDark: isDark).opacity(isDark ? 0.14 : 0.08))
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }

            HStack(spacing: 8) {
                Button {
                    onAttach()
                } label: {
                    Label("Attach in Ghostty", systemImage: "terminal.fill")
                        .font(.system(size: 12, weight: .semibold))
                }
                .buttonStyle(.borderedProminent)
                .tint(accentColor)
                .controlSize(.small)
                .disabled(isStopped)

                Button {
                    showHandbackPopover.toggle()
                } label: {
                    Label("Handback", systemImage: "arrow.uturn.left")
                        .font(.system(size: 12, weight: .medium))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(isStopped)
                .popover(isPresented: $showHandbackPopover, arrowEdge: .bottom) {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Hand Session Back to Agent")
                            .font(.system(size: 13, weight: .semibold))
                        TextField("Optional follow-up instruction…", text: $handbackPrompt)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 12.5))
                        HStack {
                            Spacer()
                            Button("Cancel") {
                                showHandbackPopover = false
                            }
                            Button("Handback") {
                                let prompt = handbackPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
                                showHandbackPopover = false
                                handbackPrompt = ""
                                onHandback(prompt.isEmpty ? nil : prompt)
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }
                    .padding(12)
                    .frame(width: 280)
                }

                Button(role: .destructive) {
                    onStop()
                } label: {
                    Label("Stop", systemImage: "stop.fill")
                        .font(.system(size: 12, weight: .medium))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(isStopped)

                Spacer()

                if let tid = session.parentTurnId, tid > 0 {
                    Button {
                        onOpenTurn(tid)
                    } label: {
                        Label("Turn #\(tid)", systemImage: "arrow.up.right.square")
                            .font(.system(size: 11.5))
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.secondary)
                }
            }
        }
        .padding(14)
        .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.84))
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(
                    isHighlighted ? accentColor : FlexokiPalette.subtleBorder(isDark: isDark),
                    lineWidth: isHighlighted ? 1.5 : 1
                )
        )
    }

    private var statusBadge: some View {
        HStack(spacing: 5) {
            Circle()
                .fill(statusColor)
                .frame(width: 7, height: 7)
            Text(statusDisplay)
                .font(.system(size: 10.5, weight: .semibold))
        }
        .foregroundStyle(statusColor)
        .padding(.horizontal, 8)
        .padding(.vertical, 2.5)
        .background(statusColor.opacity(isDark ? 0.18 : 0.11))
        .clipShape(Capsule())
    }

    private func metaBadge(_ label: String, color: Color, monospaced: Bool = false) -> some View {
        Text(label)
            .font(.system(size: 10.5, weight: .medium, design: monospaced ? .monospaced : .default))
            .foregroundStyle(color)
            .padding(.horizontal, 7)
            .padding(.vertical, 2.5)
            .background(color.opacity(isDark ? 0.15 : 0.10))
            .clipShape(Capsule())
    }

    private func relativeTimestamp(ms: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(ms) / 1000.0)
        let delta = max(0, Date().timeIntervalSince(date))
        if delta < 60 { return "Just now" }
        if delta < 3600 { return "\(Int(delta / 60))m ago" }
        if delta < 86_400 { return "\(Int(delta / 3600))h ago" }
        return "\(Int(delta / 86_400))d ago"
    }
}
