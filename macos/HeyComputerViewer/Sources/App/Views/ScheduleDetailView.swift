import SwiftUI
import ViewerShared

public struct ScheduleDetailView: View {
    @Bindable var appState: AppState
    let router: CanvasBridgeRouter

    @Environment(\.colorScheme) private var colorScheme
    @State private var showDeleteConfirmation = false
    @State private var showDefinitionExpanded = false
    @State private var selectedSection: ScheduleTab = .latestOutput

    private enum ScheduleTab: String, CaseIterable, Identifiable {
        case latestOutput = "Latest Output"
        case recentRuns = "Recent Runs"

        var id: String { rawValue }
    }

    public init(appState: AppState, router: CanvasBridgeRouter) {
        self.appState = appState
        self.router = router
    }

    private var isDark: Bool { colorScheme == .dark }
    private var accentColor: Color { FlexokiPalette.primaryAccent(for: appState.themeManager) }

    public var body: some View {
        Group {
            if let detail = appState.selectedSchedule {
                detailContent(detail)
            } else {
                emptyOverview
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(FlexokiPalette.paperBackground(isDark: isDark).opacity(0.65))
    }

    // MARK: - Empty / Overview

    private var emptyOverview: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Scheduled Actions")
                        .font(.system(size: 26, weight: .bold))
                    Text("Select a schedule from the sidebar to inspect its cadence, prompt or script, recent runs, and latest output.")
                        .font(.system(size: 13.5))
                        .foregroundStyle(.secondary)
                }

                if appState.schedules.isEmpty {
                    ContentUnavailableView(
                        "No Schedules Configured",
                        systemImage: "clock.arrow.circlepath",
                        description: Text("Scheduled briefings, checks, and scripts appear here.")
                    )
                    .padding(.top, 24)
                } else {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 250), spacing: 12)], spacing: 12) {
                        ForEach(appState.schedules) { sched in
                            Button {
                                Task { await appState.openSchedule(sched.name) }
                            } label: {
                                VStack(alignment: .leading, spacing: 7) {
                                    HStack {
                                        Text(sched.title.isEmpty ? sched.name : sched.title)
                                            .font(.system(size: 14, weight: .semibold))
                                            .lineLimit(1)
                                        Spacer()
                                        scheduleBadge(sched)
                                    }

                                    Text(sched.humanSchedule.isEmpty ? sched.scheduleSpec : sched.humanSchedule)
                                        .font(.system(size: 12))
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)

                                    if let nextRun = sched.nextRunLocal, !nextRun.isEmpty, sched.enabled {
                                        Text("Next: \(nextRun)")
                                            .font(.system(size: 11, design: .monospaced))
                                            .foregroundStyle(.tertiary)
                                    }
                                }
                                .padding(14)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.82))
                                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                                        .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                                )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .padding(28)
            .frame(maxWidth: 920, alignment: .leading)
        }
    }

    // MARK: - Detail Content

    private func detailContent(_ detail: ViewerScheduleDetail) -> some View {
        VStack(spacing: 0) {
            inspectorHeader(detail)

            Divider().opacity(0.45)

            switch selectedSection {
            case .latestOutput:
                latestOutputView(detail)
            case .recentRuns:
                recentRunsView(detail)
            }
        }
        .confirmationDialog(
            "Delete schedule \"\(detail.summary.name)\"?",
            isPresented: $showDeleteConfirmation,
            titleVisibility: .visible
        ) {
            Button("Delete Schedule", role: .destructive) {
                let target = detail.summary.name
                Task {
                    await appState.runScheduleAction(target: target, action: "delete")
                    appState.selectedSchedule = nil
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This removes the scheduled job from SQLite. Past turn history is preserved.")
        }
    }

    private func inspectorHeader(_ detail: ViewerScheduleDetail) -> some View {
        let s = detail.summary
        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Text(s.title.isEmpty ? s.name : s.title)
                            .font(.system(size: 20, weight: .bold))
                        scheduleBadge(s)
                        if s.managed {
                            metaPill("config.toml", color: FlexokiPalette.semanticBlue(isDark: isDark), monospaced: true)
                        }
                        if !s.mode.isEmpty {
                            metaPill(s.mode, color: FlexokiPalette.semanticPurple(isDark: isDark), monospaced: true)
                        }
                        if !s.profile.isEmpty && s.profile.lowercased() != "default" {
                            metaPill(s.profile, color: accentColor)
                        }
                    }

                    Text("@\(s.name)")
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(.secondary)
                }

                Spacer(minLength: 8)

                HStack(spacing: 8) {
                    Button {
                        Task { await appState.runScheduleAction(target: s.name, action: "run") }
                    } label: {
                        Label("Run Now", systemImage: "play.fill")
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(accentColor)
                    .controlSize(.small)

                    Button {
                        let action = s.enabled ? "pause" : "resume"
                        Task { await appState.runScheduleAction(target: s.name, action: action) }
                    } label: {
                        Label(s.enabled ? "Pause" : "Resume", systemImage: s.enabled ? "pause.fill" : "play.circle")
                            .font(.system(size: 12, weight: .medium))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)

                    Button(role: .destructive) {
                        showDeleteConfirmation = true
                    } label: {
                        Image(systemName: "trash")
                            .font(.system(size: 12))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled(s.managed)
                    .help(s.managed ? "Managed in config.toml — pause instead of deleting" : "Delete schedule")

                    Button {
                        Task { await appState.openSchedule(s.name) }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: 12))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("Reload schedule")
                }
            }

            // Metadata chips row
            HStack(spacing: 16) {
                metadataCell(
                    label: "Cadence",
                    value: s.humanSchedule.isEmpty ? s.scheduleSpec : s.humanSchedule,
                    subvalue: s.humanSchedule.isEmpty ? nil : s.scheduleSpec
                )
                metadataCell(
                    label: "Next Run",
                    value: s.enabled ? (s.nextRunLocal ?? "—") : "Paused"
                )
                metadataCell(
                    label: "Last Run",
                    value: s.lastRunLocal ?? "Never",
                    subvalue: s.lastStatus
                )
                metadataCell(
                    label: "Runs",
                    value: detail.maxRuns.map { "\(s.runCount) / \($0)" } ?? "\(s.runCount)"
                )
                metadataCell(
                    label: "On Failure",
                    value: detail.failureDeliver
                )
                Spacer(minLength: 0)
            }
            .padding(10)
            .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.75))
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
            )

            if let lastErr = s.lastError, !lastErr.isEmpty {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: 11.5))
                    Text("Last Error: \(lastErr)")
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

            // Collapsible Prompt / Script preview
            let hasPrompt = !detail.prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            let hasScript = !detail.script.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            if hasPrompt || hasScript {
                DisclosureGroup(isExpanded: $showDefinitionExpanded) {
                    VStack(alignment: .leading, spacing: 8) {
                        if hasScript {
                            VStack(alignment: .leading, spacing: 4) {
                                Text("SCRIPT")
                                    .font(.system(size: 10, weight: .bold))
                                    .foregroundStyle(.tertiary)
                                ScrollView {
                                    Text(detail.script)
                                        .font(.system(size: 12, design: .monospaced))
                                        .textSelection(.enabled)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .frame(maxHeight: 110)
                                .padding(8)
                                .background(Color.primary.opacity(isDark ? 0.06 : 0.04))
                                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            }
                        }
                        if hasPrompt {
                            VStack(alignment: .leading, spacing: 4) {
                                Text("PROMPT")
                                    .font(.system(size: 10, weight: .bold))
                                    .foregroundStyle(.tertiary)
                                ScrollView {
                                    Text(detail.prompt)
                                        .font(.system(size: 12.5))
                                        .textSelection(.enabled)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .frame(maxHeight: 110)
                                .padding(8)
                                .background(Color.primary.opacity(isDark ? 0.06 : 0.04))
                                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            }
                        }
                    }
                    .padding(.top, 6)
                } label: {
                    Text(hasScript && hasPrompt ? "Script & Prompt Definition" : (hasScript ? "Script Definition" : "Prompt Definition"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(.secondary)
                }
            }

            Picker("Schedule View", selection: $selectedSection) {
                Text("Latest Output").tag(ScheduleTab.latestOutput)
                Text("Recent Runs (\(detail.recentRuns.count))").tag(ScheduleTab.recentRuns)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }

    // MARK: - Latest Output Canvas

    @ViewBuilder
    private func latestOutputView(_ detail: ViewerScheduleDetail) -> some View {
        if let latest = detail.latestTurn {
            let synthThread = ViewerThread(
                id: "schedule-\(detail.summary.id)-\(latest.turnId ?? 0)",
                title: detail.summary.title.isEmpty ? detail.summary.name : detail.summary.title,
                badge: detail.summary.profile,
                createdAt: latest.createdAt,
                projectSlug: latest.projectSlug,
                activeConversationId: nil,
                dropCapHint: latest.dropCapHint,
                turns: [latest]
            )
            CanvasWebView(
                appState: appState,
                router: router,
                role: .embedded(id: "schedule-latest"),
                document: .thread(synthThread),
                topInset: 12,
                bottomInset: 28
            )
        } else {
            ContentUnavailableView(
                "No Output Recorded Yet",
                systemImage: "doc.text.magnifyingglass",
                description: Text("Click Run Now to execute this schedule and inspect its output here.")
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // MARK: - Recent Runs List

    @ViewBuilder
    private func recentRunsView(_ detail: ViewerScheduleDetail) -> some View {
        if detail.recentRuns.isEmpty {
            ContentUnavailableView(
                "No Recent Runs",
                systemImage: "clock",
                description: Text("Execution history for this schedule will appear here.")
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                LazyVStack(spacing: 8) {
                    ForEach(detail.recentRuns) { run in
                        Button {
                            Task { await appState.selectTurn(run.turnId) }
                        } label: {
                            HStack(spacing: 10) {
                                Circle()
                                    .fill(runStatusColor(run.status))
                                    .frame(width: 8, height: 8)

                                VStack(alignment: .leading, spacing: 3) {
                                    HStack(spacing: 6) {
                                        Text(run.headline.isEmpty ? "Turn #\(run.turnId)" : run.headline)
                                            .font(.system(size: 13.5, weight: .semibold))
                                            .lineLimit(1)
                                        if let token = run.suppressedToken, !token.isEmpty {
                                            metaPill("suppressed: \(token)", color: .secondary, monospaced: true)
                                        }
                                    }

                                    HStack(spacing: 8) {
                                        Text(run.createdAt)
                                        Text("·")
                                        Text("#\(run.turnId)")
                                            .font(.system(size: 11, design: .monospaced))
                                        if let ms = run.durationMs {
                                            Text("·")
                                            Text(formatDuration(ms))
                                                .font(.system(size: 11, design: .monospaced))
                                        }
                                        if run.widgetCount > 0 {
                                            Text("·")
                                            Text("\(run.widgetCount) widgets")
                                        }
                                    }
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(.secondary)

                                    if let err = run.errorMessage, !err.isEmpty {
                                        Text(err)
                                            .font(.system(size: 11.5))
                                            .foregroundStyle(FlexokiPalette.semanticRed(isDark: isDark))
                                            .lineLimit(2)
                                    }
                                }

                                Spacer()

                                Image(systemName: "chevron.right")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(.tertiary)
                            }
                            .padding(12)
                            .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.82))
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(20)
                .frame(maxWidth: 920)
                .frame(maxWidth: .infinity)
            }
        }
    }

    // MARK: - Helpers

    private func metadataCell(label: String, value: String, subvalue: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label.uppercased())
                .font(.system(size: 9.5, weight: .bold))
                .foregroundStyle(.tertiary)
            Text(value)
                .font(.system(size: 12, weight: .medium))
                .lineLimit(1)
            if let sub = subvalue, !sub.isEmpty {
                Text(sub)
                    .font(.system(size: 10.5, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
    }

    private func scheduleBadge(_ sched: ViewerScheduleSummary) -> some View {
        let label: String
        let color: Color
        if sched.running {
            label = "Running"
            color = FlexokiPalette.semanticGreen(isDark: isDark)
        } else if sched.enabled {
            label = "Enabled"
            color = FlexokiPalette.semanticCyan(isDark: isDark)
        } else {
            label = "Paused"
            color = .secondary
        }
        return metaPill(label, color: color)
    }

    private func metaPill(_ label: String, color: Color, monospaced: Bool = false) -> some View {
        Text(label)
            .font(.system(size: 10.5, weight: .semibold, design: monospaced ? .monospaced : .default))
            .foregroundStyle(color)
            .padding(.horizontal, 7)
            .padding(.vertical, 2.5)
            .background(color.opacity(isDark ? 0.16 : 0.11))
            .clipShape(Capsule())
    }

    private func runStatusColor(_ status: String) -> Color {
        switch status.lowercased() {
        case "completed", "ok", "success": return FlexokiPalette.semanticGreen(isDark: isDark)
        case "failed", "error": return FlexokiPalette.semanticRed(isDark: isDark)
        case "cancelled": return FlexokiPalette.semanticOrange(isDark: isDark)
        default: return FlexokiPalette.semanticBlue(isDark: isDark)
        }
    }

    private func formatDuration(_ ms: UInt64) -> String {
        if ms < 1000 { return "\(ms)ms" }
        return String(format: "%.1fs", Double(ms) / 1000.0)
    }
}
