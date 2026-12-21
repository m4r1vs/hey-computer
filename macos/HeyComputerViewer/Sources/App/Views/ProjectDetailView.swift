import SwiftUI
import ViewerShared

public struct ProjectDetailView: View {
    @Bindable var appState: AppState
    let router: CanvasBridgeRouter

    private enum ProjectSubTab: String, CaseIterable, Identifiable {
        case hub = "Hub"
        case subpages = "Subpages"
        case memory = "Memory"
        case threads = "Threads"
        case coding = "Coding"

        var id: String { rawValue }
    }

    @Environment(\.colorScheme) private var colorScheme
    @State private var selectedSubTab: ProjectSubTab = .hub
    @State private var projectMemoryDraft: String = ""
    @State private var projectMemoryDirty: Bool = false
    @State private var loadedMemorySlug: String?
    @State private var selectedSubpageRelPath: String?

    public init(appState: AppState, router: CanvasBridgeRouter) {
        self.appState = appState
        self.router = router
    }

    private var isDark: Bool { colorScheme == .dark }
    private var accentColor: Color { FlexokiPalette.primaryAccent(for: appState.themeManager) }

    public var body: some View {
        Group {
            if let detail = appState.selectedProject {
                detailContent(detail)
            } else {
                emptyOverview
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(FlexokiPalette.paperBackground(isDark: isDark).opacity(0.65))
        .onChange(of: appState.selectedProject?.summary.slug) { _, newSlug in
            syncMemoryDraft(for: appState.selectedProject)
            if newSlug != nil {
                selectedSubpageRelPath = nil
            }
        }
        .onChange(of: appState.selectedProject?.memory.targetContent) { _, _ in
            if !projectMemoryDirty {
                syncMemoryDraft(for: appState.selectedProject)
            }
        }
        .onAppear {
            syncMemoryDraft(for: appState.selectedProject)
        }
    }

    // MARK: - Empty / Overview State

    private var emptyOverview: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Projects")
                        .font(.system(size: 26, weight: .bold))
                    Text("Select a project from the sidebar to inspect its hub, subpages, durable memory, threads, and live coding sessions.")
                        .font(.system(size: 13.5))
                        .foregroundStyle(.secondary)
                }

                if appState.projects.isEmpty {
                    ContentUnavailableView(
                        "No Projects Loaded",
                        systemImage: "folder",
                        description: Text("Projects discovered from your Obsidian vault appear here.")
                    )
                    .padding(.top, 24)
                } else {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 12)], spacing: 12) {
                        ForEach(appState.projects) { project in
                            Button {
                                Task { await appState.openProject(project.summary.slug) }
                            } label: {
                                VStack(alignment: .leading, spacing: 8) {
                                    HStack {
                                        Text(project.summary.title)
                                            .font(.system(size: 14, weight: .semibold))
                                            .lineLimit(1)
                                        Spacer()
                                        statusPill(project.summary.status)
                                    }

                                    Text(project.summary.slug)
                                        .font(.system(size: 11.5, design: .monospaced))
                                        .foregroundStyle(.secondary)

                                    HStack(spacing: 12) {
                                        Label("\(project.threadCount) threads", systemImage: "bubble.left")
                                        if project.activeCodingCount > 0 {
                                            Label("\(project.activeCodingCount) coding", systemImage: "terminal")
                                                .foregroundStyle(FlexokiPalette.semanticCyan(isDark: isDark))
                                        }
                                    }
                                    .font(.system(size: 11))
                                    .foregroundStyle(.secondary)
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

    // MARK: - Selected Project Detail

    @ViewBuilder
    private func detailContent(_ detail: ViewerProjectDetail) -> some View {
        VStack(spacing: 0) {
            projectHeader(detail)

            Divider().opacity(0.45)

            switch selectedSubTab {
            case .hub:
                CanvasWebView(
                    appState: appState,
                    router: router,
                    role: .embedded(id: "project-hub"),
                    document: .projectHub(
                        title: detail.summary.title,
                        relPath: detail.summary.hubRelPath,
                        html: detail.hubHtml
                    ),
                    topInset: 12,
                    bottomInset: 28
                )

            case .subpages:
                subpagesTab(detail)

            case .memory:
                memoryTab(detail)

            case .threads:
                threadsTab(detail)

            case .coding:
                codingTab(detail)
            }
        }
    }

    private func projectHeader(_ detail: ViewerProjectDetail) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        Text(detail.summary.title)
                            .font(.system(size: 20, weight: .bold))
                        statusPill(detail.summary.status)
                        Text(detail.summary.slug)
                            .font(.system(size: 11.5, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
                            .clipShape(Capsule())
                    }

                    let repoItems = detail.summary.repos.isEmpty ? detail.summary.paths : detail.summary.repos
                    if !repoItems.isEmpty {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 6) {
                                ForEach(repoItems, id: \.self) { path in
                                    HStack(spacing: 4) {
                                        Image(systemName: "chevron.left.forwardslash.chevron.right")
                                            .font(.system(size: 9.5))
                                        Text(path)
                                            .font(.system(size: 11, design: .monospaced))
                                    }
                                    .foregroundStyle(.secondary)
                                    .padding(.horizontal, 8)
                                    .padding(.vertical, 3)
                                    .background(Color.primary.opacity(isDark ? 0.06 : 0.04))
                                    .clipShape(Capsule())
                                }
                            }
                        }
                    }
                }

                Spacer(minLength: 8)

                HStack(spacing: 8) {
                    Button {
                        appState.startNewThread(projectSlug: detail.summary.slug, focusComposer: true)
                    } label: {
                        Label("New Thread", systemImage: "square.and.pencil")
                            .font(.system(size: 12, weight: .medium))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)

                    Button {
                        Task { await appState.openProject(detail.summary.slug) }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: 12))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("Reload project")
                }
            }

            Picker("Project Section", selection: $selectedSubTab) {
                Text("Hub").tag(ProjectSubTab.hub)
                Text("Subpages (\(detail.subpages.count))").tag(ProjectSubTab.subpages)
                Text("Memory").tag(ProjectSubTab.memory)
                Text("Threads (\(detail.threads.count))").tag(ProjectSubTab.threads)
                Text("Coding (\(detail.codingSessions.count))").tag(ProjectSubTab.coding)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }

    // MARK: - Subpages Tab

    private func subpagesTab(_ detail: ViewerProjectDetail) -> some View {
        HSplitView {
            List(detail.subpages) { page in
                let isSelected = selectedSubpageRelPath == page.relPath
                VStack(alignment: .leading, spacing: 3) {
                    Text(page.title.isEmpty ? page.name : page.title)
                        .font(.system(size: 13, weight: isSelected ? .semibold : .medium))
                        .lineLimit(1)
                    HStack {
                        Text(page.relPath)
                            .font(.system(size: 10.5, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                        Spacer()
                        if page.bytes > 0 {
                            Text(ByteCountFormatter.string(fromByteCount: Int64(page.bytes), countStyle: .file))
                                .font(.system(size: 10, design: .monospaced))
                                .foregroundStyle(.tertiary)
                        }
                    }
                }
                .padding(.vertical, 4)
                .padding(.horizontal, 6)
                .background(isSelected ? accentColor.opacity(isDark ? 0.18 : 0.12) : Color.clear)
                .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                .contentShape(Rectangle())
                .onTapGesture {
                    selectedSubpageRelPath = page.relPath
                    Task {
                        await appState.previewProjectPage(slug: detail.summary.slug, relPath: page.relPath)
                    }
                }
            }
            .listStyle(.inset)
            .frame(minWidth: 220, idealWidth: 260, maxWidth: 340)

            Group {
                if let preview = appState.selectedProjectPage {
                    CanvasWebView(
                        appState: appState,
                        router: router,
                        role: .embedded(id: "project-subpage"),
                        document: .projectHub(
                            title: preview.title,
                            relPath: preview.relPath,
                            html: preview.html
                        ),
                        topInset: 12,
                        bottomInset: 24
                    )
                } else if detail.subpages.isEmpty {
                    ContentUnavailableView(
                        "No Subpages",
                        systemImage: "doc.text",
                        description: Text("This project does not have additional Markdown subpages yet.")
                    )
                } else {
                    ContentUnavailableView(
                        "Select a Subpage",
                        systemImage: "doc.richtext",
                        description: Text("Choose a Markdown subpage on the left to preview it.")
                    )
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // MARK: - Project Memory Tab

    private func memoryTab(_ detail: ViewerProjectDetail) -> some View {
        let mem = detail.memory
        let readOnlyChars = mem.readOnly.reduce(0) { $0 + $1.chars }
        let liveCombined = readOnlyChars + projectMemoryDraft.count
        let maxBudget = max(1, mem.maxChars > 0 ? mem.maxChars : (mem.targetMaxChars > 0 ? mem.targetMaxChars : 4000))
        let fraction = min(1.0, Double(liveCombined) / Double(maxBudget))
        let barColor: Color = fraction > 0.95
            ? FlexokiPalette.semanticRed(isDark: isDark)
            : (fraction > 0.80 ? FlexokiPalette.semanticOrange(isDark: isDark) : accentColor)

        return VStack(spacing: 12) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(mem.targetFile.isEmpty ? "Project Memory" : mem.targetFile)
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    HStack(spacing: 10) {
                        Text("\(liveCombined.formatted()) / \(maxBudget.formatted()) chars")
                            .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        ProgressView(value: fraction)
                            .tint(barColor)
                            .frame(width: 140)
                    }
                }

                Spacer()

                if projectMemoryDirty {
                    Text("Unsaved")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(FlexokiPalette.semanticOrange(isDark: isDark))
                }

                Button("Save Memory") {
                    Task {
                        await appState.saveProjectMemory(slug: detail.summary.slug, content: projectMemoryDraft)
                        projectMemoryDirty = false
                    }
                }
                .buttonStyle(.borderedProminent)
                .tint(accentColor)
                .controlSize(.small)
                .disabled(!projectMemoryDirty)
                .keyboardShortcut("s", modifiers: .command)
            }
            .padding(.horizontal, 20)
            .padding(.top, 14)

            TextEditor(text: $projectMemoryDraft)
                .font(.system(size: 13, design: .monospaced))
                .scrollContentBackground(.hidden)
                .padding(12)
                .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.86))
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                )
                .padding(.horizontal, 20)
                .padding(.bottom, 18)
                .onChange(of: projectMemoryDraft) { _, newValue in
                    projectMemoryDirty = (newValue != detail.memory.targetContent)
                }
        }
    }

    // MARK: - Project Threads Tab

    private func threadsTab(_ detail: ViewerProjectDetail) -> some View {
        Group {
            if detail.threads.isEmpty {
                ContentUnavailableView(
                    "No Threads Tagged",
                    systemImage: "bubble.left.and.text.bubble.right",
                    description: Text("Start a new thread in \(detail.summary.slug) or tag an existing thread from the toolbar.")
                )
            } else {
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(detail.threads) { entry in
                            Button {
                                Task { await appState.selectTurn(entry.turnId) }
                            } label: {
                                VStack(alignment: .leading, spacing: 5) {
                                    HStack {
                                        Text(entry.title.isEmpty ? entry.request : entry.title)
                                            .font(.system(size: 13.5, weight: .semibold))
                                            .lineLimit(1)
                                        Spacer()
                                        Text("#\(entry.turnId)")
                                            .font(.system(size: 11, design: .monospaced))
                                            .foregroundStyle(.secondary)
                                        Text(entry.createdAt)
                                            .font(.system(size: 11))
                                            .foregroundStyle(.tertiary)
                                    }

                                    let preview = entry.snippet.isEmpty ? entry.answerSnippet : entry.snippet
                                    if !preview.isEmpty {
                                        Text(preview)
                                            .font(.system(size: 12))
                                            .foregroundStyle(.secondary)
                                            .lineLimit(2)
                                    }
                                }
                                .padding(12)
                                .frame(maxWidth: .infinity, alignment: .leading)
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
                }
            }
        }
    }

    // MARK: - Project Coding Tab

    private func codingTab(_ detail: ViewerProjectDetail) -> some View {
        Group {
            if detail.codingSessions.isEmpty {
                ContentUnavailableView(
                    "No Coding Sessions",
                    systemImage: "terminal",
                    description: Text("Coding sessions linked to \(detail.summary.slug) will appear here.")
                )
            } else {
                ScrollView {
                    LazyVStack(spacing: 10) {
                        ForEach(detail.codingSessions) { session in
                            CodingSessionCard(
                                session: session,
                                isDark: isDark,
                                accentColor: accentColor,
                                isHighlighted: false,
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
                        }
                    }
                    .padding(20)
                }
            }
        }
    }

    // MARK: - Helpers

    private func syncMemoryDraft(for detail: ViewerProjectDetail?) {
        guard let detail else {
            loadedMemorySlug = nil
            projectMemoryDraft = ""
            projectMemoryDirty = false
            return
        }
        if loadedMemorySlug != detail.summary.slug || !projectMemoryDirty {
            loadedMemorySlug = detail.summary.slug
            projectMemoryDraft = detail.memory.targetContent
            projectMemoryDirty = false
        }
    }

    private func statusPill(_ status: String) -> some View {
        let color: Color = switch status.lowercased() {
        case "active": FlexokiPalette.semanticGreen(isDark: isDark)
        case "paused", "on-hold": FlexokiPalette.semanticYellow(isDark: isDark)
        case "planning": FlexokiPalette.semanticBlue(isDark: isDark)
        default: .secondary
        }
        return Text(status.capitalized)
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(color)
            .padding(.horizontal, 8)
            .padding(.vertical, 2.5)
            .background(color.opacity(isDark ? 0.16 : 0.11))
            .clipShape(Capsule())
    }
}
