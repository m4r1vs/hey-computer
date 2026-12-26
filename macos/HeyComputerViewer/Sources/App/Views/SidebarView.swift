import SwiftUI
import ViewerShared

public struct SidebarView: View {
    @Bindable var appState: AppState
    let recallFocusTrigger: Int
    @Binding var selectedCodingSessionId: String?

    @FocusState private var isRecallSearchFocused: Bool
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var recallDebounceTask: Task<Void, Never>?
    @State private var pulseOpacity: Double = 1.0
    @State private var hoveredActiveTurnId: UInt64?

    public init(
        appState: AppState,
        recallFocusTrigger: Int,
        selectedCodingSessionId: Binding<String?>
    ) {
        self.appState = appState
        self.recallFocusTrigger = recallFocusTrigger
        self._selectedCodingSessionId = selectedCodingSessionId
    }

    private var isDark: Bool {
        colorScheme == .dark
    }

    private var accentColor: Color {
        FlexokiPalette.primaryAccent(for: appState.themeManager)
    }

    private var mergedActiveThreads: [ViewerActiveThread] {
        var byTurn: [UInt64: ViewerActiveThread] = [:]
        for item in appState.historyFeed.activeThreads {
            byTurn[item.turnId] = item
        }
        for item in appState.status.activeThreads {
            byTurn[item.turnId] = item
        }
        return byTurn.values.sorted { lhs, rhs in
            let lAtt = lhs.status == "needs_attention" || lhs.pendingQuestion != nil
            let rAtt = rhs.status == "needs_attention" || rhs.pendingQuestion != nil
            if lAtt != rAtt { return lAtt }
            return lhs.turnId > rhs.turnId
        }
    }

    private var needsAttentionCount: Int {
        let derived = mergedActiveThreads.filter {
            $0.status == "needs_attention" || $0.pendingQuestion != nil
        }.count
        return max(derived, appState.status.pendingQuestionsCount)
    }

    private var activeThreadCount: Int {
        mergedActiveThreads.count
    }

    private var activeCodingCount: Int {
        let live = appState.codingSessions.filter {
            let st = $0.status.lowercased()
            return st == "running" || st == "idle" || st == "needs_attention"
        }.count
        return max(live, appState.status.codingSessionsCount)
    }

    public var body: some View {
        VStack(spacing: 0) {
            sectionPicker
                .padding(.horizontal, 12)
                .padding(.top, 10)
                .padding(.bottom, 8)

            Divider()
                .opacity(0.45)

            switch appState.selectedTab {
            case .threads:
                threadsSidebarContent
            case .projects:
                projectsSidebarContent
            case .schedules:
                schedulesSidebarContent
            case .memory:
                memorySidebarContent
            case .coding:
                codingSidebarContent
            }

            Divider()
                .opacity(0.45)

            daemonStatusFooter
        }
        .navigationSplitViewColumnWidth(min: 230, ideal: 256, max: 310)
        .onAppear {
            if !reduceMotion {
                withAnimation(.easeInOut(duration: 1.05).repeatForever(autoreverses: true)) {
                    pulseOpacity = 0.35
                }
            }
        }
        .onChange(of: recallFocusTrigger) { _, _ in
            if appState.selectedTab != .threads {
                appState.selectedTab = .threads
            }
            DispatchQueue.main.async {
                isRecallSearchFocused = true
            }
        }
        .onChange(of: appState.selectedTab) { _, nextTab in
            appState.sidebarSelectionIndex = 0
            Task {
                switch nextTab {
                case .threads:
                    if appState.historyFeed.items.isEmpty && appState.historyFeed.activeThreads.isEmpty {
                        await appState.loadHistory(query: appState.recallQuery)
                    }
                case .projects:
                    if appState.projects.isEmpty {
                        await appState.loadProjects()
                    }
                case .schedules:
                    if appState.schedules.isEmpty {
                        await appState.loadSchedules()
                    }
                case .memory:
                    if appState.memorySnapshot == nil {
                        await appState.loadMemory()
                    }
                case .coding:
                    await appState.loadCodingSessions()
                }
            }
        }
        .onDisappear {
            recallDebounceTask?.cancel()
        }
    }

    // MARK: - Top 5-Section Icon Picker

    private var sectionPicker: some View {
        HStack(spacing: 4) {
            ForEach(Array(SidebarTab.allCases.enumerated()), id: \.element.id) { index, tab in
                let selected = appState.selectedTab == tab
                Button {
                    appState.selectedTab = tab
                } label: {
                    ZStack(alignment: .topTrailing) {
                        Image(systemName: tab.systemImage)
                            .font(.system(size: 13.5, weight: selected ? .semibold : .regular))
                            .foregroundStyle(selected ? accentColor : .secondary)
                            .frame(maxWidth: .infinity)
                            .frame(height: 28)
                            .background(
                                selected
                                    ? accentColor.opacity(isDark ? 0.18 : 0.12)
                                    : Color.clear
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .contentShape(Rectangle())

                        if tab == .threads {
                            if needsAttentionCount > 0 {
                                badgeDot(
                                    count: needsAttentionCount,
                                    color: FlexokiPalette.semanticOrange(isDark: isDark)
                                )
                            } else if activeThreadCount > 0 {
                                badgeDot(
                                    count: activeThreadCount,
                                    color: accentColor
                                )
                            }
                        } else if tab == .coding && activeCodingCount > 0 {
                            badgeDot(
                                count: activeCodingCount,
                                color: FlexokiPalette.semanticCyan(isDark: isDark)
                            )
                        }
                    }
                }
                .buttonStyle(.plain)
                .help("\(tab.title) (⌘\(index + 1))")
            }
        }
        .padding(3)
        .background(Color.primary.opacity(isDark ? 0.06 : 0.04))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
    }

    private func badgeDot(count: Int, color: Color) -> some View {
        Text(count > 9 ? "9+" : "\(count)")
            .font(.system(size: 9, weight: .bold, design: .rounded))
            .foregroundStyle(.white)
            .padding(.horizontal, 4)
            .frame(minWidth: 14, minHeight: 14)
            .background(color)
            .clipShape(Capsule())
            .offset(x: -3, y: 1)
    }

    // MARK: - 1. Threads & Recall Search

    private var threadsSidebarContent: some View {
        VStack(spacing: 0) {
            HStack(spacing: 7) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(.secondary)

                TextField("Search conversations… (⌘K)", text: $appState.recallQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12.5))
                    .focused($isRecallSearchFocused)
                    .onSubmit {
                        recallDebounceTask?.cancel()
                        Task { await appState.loadHistory(query: appState.recallQuery) }
                    }

                if !appState.recallQuery.isEmpty {
                    Button {
                        appState.recallQuery = ""
                        recallDebounceTask?.cancel()
                        Task { await appState.loadHistory(query: "") }
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .help("Clear search")
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(Color.primary.opacity(isDark ? 0.07 : 0.05))
            .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .onChange(of: appState.recallQuery) { _, nextQuery in
                recallDebounceTask?.cancel()
                recallDebounceTask = Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(250))
                    guard !Task.isCancelled else { return }
                    await appState.loadHistory(query: nextQuery)
                }
            }

            ScrollViewReader { scrollProxy in
                let activeIndexMap = Dictionary(
                    uniqueKeysWithValues: appState.historyFeed.activeThreads.enumerated().map { ($1.turnId, $0) }
                )
                let activeBaseCount = appState.historyFeed.activeThreads.count
                let historyIndexMap = Dictionary(
                    uniqueKeysWithValues: appState.historyFeed.items.enumerated().map { ($1.turnId, activeBaseCount + $0) }
                )

                List {
                    if !mergedActiveThreads.isEmpty {
                        Section("Active") {
                            ForEach(mergedActiveThreads) { active in
                                let kbIndex = activeIndexMap[active.turnId]
                                activeThreadRow(active, keyboardIndex: kbIndex)
                                    .id(kbIndex.map { "kb-thread-\($0)" } ?? "active-\(active.turnId)")
                            }
                        }
                    }

                    let groups = groupedHistoryItems(appState.historyFeed.items)
                    if groups.isEmpty && mergedActiveThreads.isEmpty {
                        VStack(spacing: 8) {
                            Image(systemName: appState.recallQuery.isEmpty ? "bubble.left.and.text.bubble.right" : "magnifyingglass")
                                .font(.system(size: 22))
                                .foregroundStyle(.tertiary)
                            Text(appState.recallQuery.isEmpty ? appState.copy.empty.conversations : "No matches for \"\(appState.recallQuery)\"")
                                .font(.system(size: 12.5))
                                .foregroundStyle(.secondary)
                                .multilineTextAlignment(.center)
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 28)
                        .listRowSeparator(.hidden)
                    } else {
                        ForEach(groups, id: \.header) { group in
                            Section(group.header) {
                                ForEach(group.entries) { entry in
                                    let kbIndex = historyIndexMap[entry.turnId]
                                    historyEntryRow(entry, keyboardIndex: kbIndex)
                                        .id(kbIndex.map { "kb-thread-\($0)" } ?? "entry-\(entry.turnId)")
                                }
                            }
                        }
                    }
                }
                .listStyle(.sidebar)
                .scrollContentBackground(.hidden)
                .onChange(of: appState.sidebarSelectionIndex) { _, nextIdx in
                    guard appState.selectedTab == .threads else { return }
                    withAnimation(.easeInOut(duration: 0.12)) {
                        scrollProxy.scrollTo("kb-thread-\(nextIdx)", anchor: .center)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func activeThreadRow(_ active: ViewerActiveThread, keyboardIndex: Int?) -> some View {
        let isNeedsAttention = active.status == "needs_attention" || active.pendingQuestion != nil
        let isSelected = appState.selectedTurnId == active.turnId
        let isHovered = hoveredActiveTurnId == active.turnId
        let isKeyboardHighlighted = appState.sidebarVisible && keyboardIndex == appState.sidebarSelectionIndex

        HStack(alignment: .top, spacing: 8) {
            Circle()
                .fill(isNeedsAttention ? FlexokiPalette.semanticOrange(isDark: isDark) : FlexokiPalette.semanticGreen(isDark: isDark))
                .frame(width: 8, height: 8)
                .opacity(reduceMotion ? 1.0 : pulseOpacity)
                .padding(.top, 5)

            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(activeTitle(for: active))
                        .font(.system(size: 13, weight: .semibold))
                        .lineLimit(1)

                    Spacer(minLength: 4)

                    ZStack(alignment: .trailing) {
                        Group {
                            if isNeedsAttention {
                                Text(appState.copy.turn.needsInputShort)
                                    .font(.system(size: 10, weight: .semibold))
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 1.5)
                                    .background(FlexokiPalette.semanticOrange(isDark: isDark))
                                    .clipShape(Capsule())
                            } else if active.elapsedSecs > 0 {
                                Text("\(active.elapsedSecs)s")
                                    .font(.system(size: 10.5, design: .monospaced))
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .opacity(isHovered ? 0 : 1)

                        Button {
                            Task { await appState.cancelActiveStream(conversationId: active.conversationId) }
                        } label: {
                            Image(systemName: "stop.circle.fill")
                                .font(.system(size: 15))
                                .foregroundStyle(FlexokiPalette.semanticRed(isDark: isDark).opacity(0.88))
                        }
                        .buttonStyle(.plain)
                        .help("Stop running conversation")
                        .opacity(isHovered ? 1 : 0)
                        .allowsHitTesting(isHovered)
                    }
                }

                if let question = active.pendingQuestion?.question, !question.isEmpty {
                    Text(question)
                        .font(.system(size: 11.5))
                        .foregroundStyle(FlexokiPalette.semanticOrange(isDark: isDark))
                        .lineLimit(2)
                } else if let statusText = active.latestStatus, !statusText.isEmpty {
                    Text(statusText)
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                HStack(spacing: 5) {
                    if !active.profile.isEmpty && active.profile.lowercased() != "default" {
                        pillTag(active.profile, color: accentColor)
                    }
                    if let slug = active.projectSlug, !slug.isEmpty {
                        pillTag(slug, color: FlexokiPalette.semanticCyan(isDark: isDark), monospaced: true)
                    }
                }
            }
        }
        .padding(.vertical, 4)
        .padding(.horizontal, 6)
        .background(
            isSelected || isKeyboardHighlighted
                ? accentColor.opacity(isDark ? (isKeyboardHighlighted ? 0.22 : 0.16) : (isKeyboardHighlighted ? 0.15 : 0.10))
                : (isNeedsAttention ? FlexokiPalette.semanticOrange(isDark: isDark).opacity(isDark ? 0.12 : 0.08) : Color.clear)
        )
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .stroke(isKeyboardHighlighted ? accentColor.opacity(0.75) : Color.clear, lineWidth: 1.25)
        )
        .contentShape(Rectangle())
        .onHover { inside in
            if inside {
                hoveredActiveTurnId = active.turnId
            } else if hoveredActiveTurnId == active.turnId {
                hoveredActiveTurnId = nil
            }
        }
        .onTapGesture {
            if let keyboardIndex {
                appState.sidebarSelectionIndex = keyboardIndex
            }
            Task { await appState.selectTurn(active.turnId) }
        }
        // For everyone who does not hover.
        .contextMenu {
            Button("Stop running conversation", systemImage: "stop.circle") {
                Task { await appState.cancelActiveStream(conversationId: active.conversationId) }
            }
        }
        .accessibilityAction(named: "Stop running conversation") {
            Task { await appState.cancelActiveStream(conversationId: active.conversationId) }
        }
    }

    @ViewBuilder
    private func historyEntryRow(_ entry: HistoryEntry, keyboardIndex: Int?) -> some View {
        let isSelected = appState.selectedTurnId == entry.turnId
            || (appState.activeThread?.turns.contains(where: { $0.turnId == entry.turnId }) ?? false)
        let isKeyboardHighlighted = appState.sidebarVisible && keyboardIndex == appState.sidebarSelectionIndex

        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if entry.isStt {
                    Image(systemName: "waveform")
                        .font(.system(size: 10.5))
                        .foregroundStyle(.secondary)
                }

                Text(historyTitle(for: entry))
                    .font(.system(size: 13, weight: (isSelected || isKeyboardHighlighted) ? .semibold : .medium))
                    .lineLimit(1)

                Spacer(minLength: 4)

                Text(shortRelativeTime(for: entry))
                    .font(.system(size: 10.5))
                    .foregroundStyle(.tertiary)
            }

            let preview = entry.snippet.isEmpty ? entry.answerSnippet : entry.snippet
            if !preview.isEmpty {
                Text(preview)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }

            HStack(spacing: 5) {
                let badgeLabel = !entry.profile.isEmpty ? entry.profile : entry.badge
                if !badgeLabel.isEmpty && badgeLabel.lowercased() != "default" && badgeLabel.lowercased() != "thread" {
                    pillTag(badgeLabel, color: profileBadgeColor(badgeLabel))
                }

                if let slug = entry.projectSlug, !slug.isEmpty {
                    pillTag(slug, color: FlexokiPalette.semanticCyan(isDark: isDark), monospaced: true)
                }

                if entry.turnCount > 1 {
                    Text(entry.turnCount == 1 ? "1 turn" : "\(entry.turnCount) turns")
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(.tertiary)
                }
            }
        }
        .padding(.vertical, 5)
        .padding(.horizontal, 6)
        .background(
            isSelected || isKeyboardHighlighted
                ? accentColor.opacity(isDark ? (isKeyboardHighlighted ? 0.22 : 0.16) : (isKeyboardHighlighted ? 0.15 : 0.10))
                : Color.clear
        )
        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .stroke(isKeyboardHighlighted ? accentColor.opacity(0.75) : Color.clear, lineWidth: 1.25)
        )
        .contentShape(Rectangle())
        .onTapGesture {
            if let keyboardIndex {
                appState.sidebarSelectionIndex = keyboardIndex
            }
            Task { await appState.selectTurn(entry.turnId) }
        }
    }

    // MARK: - 2. Projects Tab

    private var projectsSidebarContent: some View {
        ScrollViewReader { scrollProxy in
            List {
                Section {
                    if appState.projects.isEmpty {
                        emptySidebarRow(icon: "folder", text: appState.copy.empty.projects)
                    } else {
                        ForEach(Array(appState.projects.enumerated()), id: \.element.id) { idx, project in
                            let isSelected = appState.selectedProject?.summary.slug == project.summary.slug
                            let isKeyboardHighlighted = appState.sidebarVisible && idx == appState.sidebarSelectionIndex
                            HStack(spacing: 9) {
                                Circle()
                                    .fill(projectStatusColor(project.summary.status))
                                    .frame(width: 8, height: 8)

                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 4) {
                                        Text(project.summary.title)
                                            .font(.system(size: 13, weight: (isSelected || isKeyboardHighlighted) ? .semibold : .medium))
                                            .lineLimit(1)
                                        if project.summary.pinned {
                                            Image(systemName: "pin.fill")
                                                .font(.system(size: 9.5))
                                                .foregroundStyle(accentColor)
                                        }
                                    }

                                    Text(project.summary.slug)
                                        .font(.system(size: 11, design: .monospaced))
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                }

                                Spacer(minLength: 4)

                                HStack(spacing: 5) {
                                    if project.threadCount > 0 {
                                        Label("\(project.threadCount)", systemImage: "bubble.left")
                                            .font(.system(size: 10.5))
                                            .foregroundStyle(.secondary)
                                    }
                                    if project.activeCodingCount > 0 {
                                        Label("\(project.activeCodingCount)", systemImage: "terminal")
                                            .font(.system(size: 10.5, weight: .semibold))
                                            .foregroundStyle(FlexokiPalette.semanticCyan(isDark: isDark))
                                    }
                                }
                            }
                            .padding(.vertical, 5)
                            .padding(.horizontal, 6)
                            .background(
                                isSelected || isKeyboardHighlighted
                                    ? accentColor.opacity(isDark ? (isKeyboardHighlighted ? 0.22 : 0.16) : (isKeyboardHighlighted ? 0.15 : 0.10))
                                    : Color.clear
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .stroke(isKeyboardHighlighted ? accentColor.opacity(0.75) : Color.clear, lineWidth: 1.25)
                            )
                            .contentShape(Rectangle())
                            .onTapGesture {
                                appState.sidebarSelectionIndex = idx
                                Task { await appState.openProject(project.summary.slug) }
                            }
                            .id("kb-project-\(idx)")
                        }
                    }
                } header: {
                    HStack {
                        Text(appState.copy.sections.projects)
                        Spacer()
                        Button {
                            Task { await appState.loadProjects() }
                        } label: {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 11))
                        }
                        .buttonStyle(.plain)
                        .help("Refresh projects")
                    }
                }
            }
            .listStyle(.sidebar)
            .scrollContentBackground(.hidden)
            .onChange(of: appState.sidebarSelectionIndex) { _, nextIdx in
                guard appState.selectedTab == .projects else { return }
                withAnimation(.easeInOut(duration: 0.12)) {
                    scrollProxy.scrollTo("kb-project-\(nextIdx)", anchor: .center)
                }
            }
        }
    }

    // MARK: - 3. Schedules Tab

    private var schedulesSidebarContent: some View {
        ScrollViewReader { scrollProxy in
            List {
                Section {
                    if appState.schedules.isEmpty {
                        emptySidebarRow(icon: "clock.arrow.circlepath", text: appState.copy.empty.schedules)
                    } else {
                        ForEach(Array(appState.schedules.enumerated()), id: \.element.id) { idx, sched in
                            let isSelected = appState.selectedSchedule?.summary.name == sched.name
                            let isKeyboardHighlighted = appState.sidebarVisible && idx == appState.sidebarSelectionIndex
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 7) {
                                    Circle()
                                        .fill(scheduleStatusColor(sched))
                                        .frame(width: 8, height: 8)
                                        .opacity(sched.running && !reduceMotion ? pulseOpacity : 1.0)

                                    Text(sched.title.isEmpty ? sched.name : sched.title)
                                        .font(.system(size: 13, weight: (isSelected || isKeyboardHighlighted) ? .semibold : .medium))
                                        .lineLimit(1)

                                    Spacer(minLength: 4)

                                    if sched.running {
                                        pillTag("Running", color: FlexokiPalette.semanticGreen(isDark: isDark))
                                    } else if !sched.enabled {
                                        pillTag(appState.copy.schedules.paused, color: .secondary)
                                    }
                                }

                                let cadence = sched.humanSchedule.isEmpty ? sched.scheduleSpec : sched.humanSchedule
                                if !cadence.isEmpty {
                                    Text(cadence)
                                        .font(.system(size: 11.5))
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                }

                                if let nextRun = sched.nextRunLocal, !nextRun.isEmpty, sched.enabled {
                                    Text("Next: \(nextRun)")
                                        .font(.system(size: 10.5, design: .monospaced))
                                        .foregroundStyle(.tertiary)
                                        .lineLimit(1)
                                }
                            }
                            .padding(.vertical, 5)
                            .padding(.horizontal, 6)
                            .background(
                                isSelected || isKeyboardHighlighted
                                    ? accentColor.opacity(isDark ? (isKeyboardHighlighted ? 0.22 : 0.16) : (isKeyboardHighlighted ? 0.15 : 0.10))
                                    : Color.clear
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .stroke(isKeyboardHighlighted ? accentColor.opacity(0.75) : Color.clear, lineWidth: 1.25)
                            )
                            .contentShape(Rectangle())
                            .onTapGesture {
                                appState.sidebarSelectionIndex = idx
                                Task { await appState.openSchedule(sched.name) }
                            }
                            .id("kb-schedule-\(idx)")
                        }
                    }
                } header: {
                    HStack {
                        Text(appState.copy.sections.schedules)
                        Spacer()
                        Button {
                            Task { await appState.loadSchedules() }
                        } label: {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 11))
                        }
                        .buttonStyle(.plain)
                        .help("Refresh schedules")
                    }
                }
            }
            .listStyle(.sidebar)
            .scrollContentBackground(.hidden)
            .onChange(of: appState.sidebarSelectionIndex) { _, nextIdx in
                guard appState.selectedTab == .schedules else { return }
                withAnimation(.easeInOut(duration: 0.12)) {
                    scrollProxy.scrollTo("kb-schedule-\(nextIdx)", anchor: .center)
                }
            }
        }
    }

    // MARK: - 4. Memory Tab

    private var memorySidebarContent: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Label(appState.copy.sections.memory, systemImage: "brain")
                            .font(.system(size: 13, weight: .semibold))
                        Spacer()
                        Button {
                            Task { await appState.loadMemory() }
                        } label: {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 11.5))
                        }
                        .buttonStyle(.plain)
                        .help("Refresh memory")
                    }

                    if let snap = appState.memorySnapshot {
                        let readOnlyChars = snap.readOnly.reduce(0) { $0 + $1.chars }
                        let liveCombined = readOnlyChars + appState.memoryDraft.count
                        let maxBudget = max(1, snap.maxChars)
                        let fraction = min(1.0, Double(liveCombined) / Double(maxBudget))
                        let barColor: Color = fraction > 0.95
                            ? FlexokiPalette.semanticRed(isDark: isDark)
                            : (fraction > 0.80 ? FlexokiPalette.semanticOrange(isDark: isDark) : accentColor)

                        VStack(alignment: .leading, spacing: 5) {
                            HStack {
                                Text("\(liveCombined.formatted()) / \(snap.maxChars.formatted()) chars")
                                    .font(.system(size: 12, weight: .medium, design: .monospaced))
                                Spacer()
                                Text("\(Int((fraction * 100).rounded()))%")
                                    .font(.system(size: 11, design: .monospaced))
                                    .foregroundStyle(.secondary)
                            }

                            GeometryReader { geo in
                                ZStack(alignment: .leading) {
                                    Capsule()
                                        .fill(Color.primary.opacity(isDark ? 0.12 : 0.08))
                                    Capsule()
                                        .fill(barColor)
                                        .frame(width: max(4, geo.size.width * fraction))
                                }
                            }
                            .frame(height: 6)
                        }

                        if !snap.targetFile.isEmpty {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("WRITABLE FILE")
                                    .font(.system(size: 9.5, weight: .bold))
                                    .foregroundStyle(.tertiary)
                                Text(URL(fileURLWithPath: snap.targetFile).lastPathComponent)
                                    .font(.system(size: 11.5, design: .monospaced))
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }

                        if appState.memoryDirty {
                            HStack(spacing: 5) {
                                Circle()
                                    .fill(FlexokiPalette.semanticOrange(isDark: isDark))
                                    .frame(width: 6, height: 6)
                                Text("Unsaved edits (⌘S)")
                                    .font(.system(size: 11, weight: .medium))
                                    .foregroundStyle(FlexokiPalette.semanticOrange(isDark: isDark))
                            }
                        }
                    } else {
                        Text("Loading memory…")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(12)
                .background(Color.primary.opacity(isDark ? 0.06 : 0.04))
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))

                if let snap = appState.memorySnapshot, !snap.readOnly.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("READ-ONLY SOURCES")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundStyle(.tertiary)
                            .padding(.horizontal, 4)

                        ForEach(snap.readOnly) { file in
                            HStack {
                                Image(systemName: "lock.doc")
                                    .font(.system(size: 11))
                                    .foregroundStyle(.secondary)
                                Text(URL(fileURLWithPath: file.path).lastPathComponent)
                                    .font(.system(size: 12, design: .monospaced))
                                    .lineLimit(1)
                                Spacer()
                                Text("\(file.chars)")
                                    .font(.system(size: 11, design: .monospaced))
                                    .foregroundStyle(.tertiary)
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 6)
                            .background(Color.primary.opacity(isDark ? 0.04 : 0.03))
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                        }
                    }
                }
            }
            .padding(12)
        }
    }

    // MARK: - 5. Coding Tab

    private var codingSidebarContent: some View {
        ScrollViewReader { scrollProxy in
            List {
                Section {
                    if appState.codingSessions.isEmpty {
                        emptySidebarRow(icon: "terminal", text: appState.copy.empty.codingSessions)
                    } else {
                        ForEach(Array(appState.codingSessions.enumerated()), id: \.element.id) { idx, session in
                            let isSelected = selectedCodingSessionId == session.id
                            let isKeyboardHighlighted = appState.sidebarVisible && idx == appState.sidebarSelectionIndex
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 7) {
                                    Circle()
                                        .fill(codingStatusColor(session.status))
                                        .frame(width: 8, height: 8)
                                        .opacity(session.status.lowercased() == "running" && !reduceMotion ? pulseOpacity : 1.0)

                                    Text(codingSessionTitle(session))
                                        .font(.system(size: 13, weight: (isSelected || isKeyboardHighlighted) ? .semibold : .medium))
                                        .lineLimit(1)
                                }

                                HStack(spacing: 5) {
                                    if !session.cli.isEmpty {
                                        pillTag(session.cli, color: accentColor, monospaced: true)
                                    }
                                    let hostLabel = session.sandboxId.map { "sandbox:\($0)" } ?? "@\(session.targetHost)"
                                    pillTag(hostLabel, color: FlexokiPalette.semanticCyan(isDark: isDark), monospaced: true)
                                }
                            }
                            .padding(.vertical, 5)
                            .padding(.horizontal, 6)
                            .background(
                                isSelected || isKeyboardHighlighted
                                    ? accentColor.opacity(isDark ? (isKeyboardHighlighted ? 0.22 : 0.16) : (isKeyboardHighlighted ? 0.15 : 0.10))
                                    : Color.clear
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .stroke(isKeyboardHighlighted ? accentColor.opacity(0.75) : Color.clear, lineWidth: 1.25)
                            )
                            .contentShape(Rectangle())
                            .onTapGesture {
                                appState.sidebarSelectionIndex = idx
                                selectedCodingSessionId = session.id
                            }
                            .id("kb-coding-\(idx)")
                        }
                    }
                } header: {
                    HStack {
                        Text(appState.copy.sections.codingSessions)
                        Spacer()
                        Button {
                            Task { await appState.loadCodingSessions() }
                        } label: {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 11))
                        }
                        .buttonStyle(.plain)
                        .help("Refresh coding sessions")
                    }
                }
            }
            .listStyle(.sidebar)
            .scrollContentBackground(.hidden)
            .onChange(of: appState.sidebarSelectionIndex) { _, nextIdx in
                guard appState.selectedTab == .coding else { return }
                withAnimation(.easeInOut(duration: 0.12)) {
                    scrollProxy.scrollTo("kb-coding-\(nextIdx)", anchor: .center)
                }
            }
        }
    }

    // MARK: - Footer

    private var daemonStatusFooter: some View {
        HStack(spacing: 7) {
            Circle()
                .fill(appState.status.daemonConnected ? FlexokiPalette.semanticGreen(isDark: isDark) : FlexokiPalette.semanticOrange(isDark: isDark))
                .frame(width: 7, height: 7)

            Text(appState.status.daemonConnected ? appState.copy.status.connected : appState.copy.status.offline)
                .font(.system(size: 11.5, weight: .medium))
                .foregroundStyle(.secondary)

            if appState.status.remoteMode {
                pillTag("Remote", color: FlexokiPalette.semanticBlue(isDark: isDark))
            }

            Spacer()

            Button {
                Task {
                    await appState.refreshStatus()
                    await appState.loadHistory(query: appState.recallQuery)
                }
            } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .help("Refresh connection status")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
    }

    // MARK: - Shared Helpers

    private func emptySidebarRow(icon: String, text: String) -> some View {
        VStack(spacing: 8) {
            Image(systemName: icon)
                .font(.system(size: 20))
                .foregroundStyle(.tertiary)
            Text(text)
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 24)
        .listRowSeparator(.hidden)
    }

    private func pillTag(_ text: String, color: Color, monospaced: Bool = false) -> some View {
        Text(text)
            .font(.system(size: 10, weight: .medium, design: monospaced ? .monospaced : .default))
            .foregroundStyle(color)
            .padding(.horizontal, 6)
            .padding(.vertical, 1.5)
            .background(color.opacity(isDark ? 0.16 : 0.11))
            .clipShape(Capsule())
    }

    private func activeTitle(for active: ViewerActiveThread) -> String {
        if !active.title.isEmpty { return active.title }
        if !active.request.isEmpty { return active.request }
        return "Turn #\(active.turnId)"
    }

    private func historyTitle(for entry: HistoryEntry) -> String {
        if !entry.title.isEmpty { return entry.title }
        if !entry.request.isEmpty { return entry.request }
        if !entry.prompt.isEmpty { return entry.prompt }
        return "Turn #\(entry.turnId)"
    }

    private func codingSessionTitle(_ session: CodingSessionItem) -> String {
        if !session.title.isEmpty { return session.title }
        if !session.cwd.isEmpty { return URL(fileURLWithPath: session.cwd).lastPathComponent }
        return session.id
    }

    private func shortRelativeTime(for entry: HistoryEntry) -> String {
        if entry.createdAtMs > 0 {
            let date = Date(timeIntervalSince1970: TimeInterval(entry.createdAtMs) / 1000.0)
            let delta = Date().timeIntervalSince(date)
            if delta < 60 { return "now" }
            if delta < 3600 { return "\(Int(delta / 60))m" }
            if delta < 86_400 { return "\(Int(delta / 3600))h" }
            if delta < 7 * 86_400 { return "\(Int(delta / 86_400))d" }
        }
        return entry.createdAt
    }

    private struct HistoryDateGroup {
        let header: String
        let entries: [HistoryEntry]
    }

    private func groupedHistoryItems(_ items: [HistoryEntry]) -> [HistoryDateGroup] {
        guard !items.isEmpty else { return [] }
        let todayStr = Self.ymdString(Date())
        let yesterdayStr = Self.ymdString(Calendar.current.date(byAdding: .day, value: -1, to: Date()) ?? Date())

        var orderedKeys: [String] = []
        var buckets: [String: [HistoryEntry]] = [:]

        for entry in items {
            let rawKey = entry.createdDate.trimmingCharacters(in: .whitespacesAndNewlines)
            let label: String
            if rawKey.isEmpty {
                label = "Recent"
            } else if rawKey == todayStr {
                label = "Today"
            } else if rawKey == yesterdayStr {
                label = "Yesterday"
            } else {
                label = rawKey
            }
            if buckets[label] == nil {
                orderedKeys.append(label)
                buckets[label] = []
            }
            buckets[label]?.append(entry)
        }

        return orderedKeys.compactMap { key in
            guard let list = buckets[key], !list.isEmpty else { return nil }
            return HistoryDateGroup(header: key, entries: list)
        }
    }

    private static func ymdString(_ date: Date) -> String {
        let fmt = DateFormatter()
        fmt.calendar = Calendar(identifier: .gregorian)
        fmt.locale = Locale(identifier: "en_US_POSIX")
        fmt.dateFormat = "yyyy-MM-dd"
        return fmt.string(from: date)
    }

    private func profileBadgeColor(_ badge: String) -> Color {
        switch badge.lowercased() {
        case "fast": return FlexokiPalette.semanticGreen(isDark: isDark)
        case "deep": return FlexokiPalette.semanticPurple(isDark: isDark)
        case "carbon": return FlexokiPalette.semanticOrange(isDark: isDark)
        case "automated": return FlexokiPalette.semanticBlue(isDark: isDark)
        default: return accentColor
        }
    }

    private func projectStatusColor(_ status: String) -> Color {
        switch status.lowercased() {
        case "active": return FlexokiPalette.semanticGreen(isDark: isDark)
        case "paused", "on-hold", "hold": return FlexokiPalette.semanticYellow(isDark: isDark)
        case "planning", "idea": return FlexokiPalette.semanticBlue(isDark: isDark)
        default: return .secondary
        }
    }

    private func scheduleStatusColor(_ sched: ViewerScheduleSummary) -> Color {
        if sched.running { return FlexokiPalette.semanticGreen(isDark: isDark) }
        if sched.consecutiveFailures > 0 { return FlexokiPalette.semanticRed(isDark: isDark) }
        return sched.enabled ? FlexokiPalette.semanticCyan(isDark: isDark) : .secondary
    }

    private func codingStatusColor(_ status: String) -> Color {
        switch status.lowercased() {
        case "running": return FlexokiPalette.semanticGreen(isDark: isDark)
        case "needs_attention": return FlexokiPalette.semanticOrange(isDark: isDark)
        case "idle": return FlexokiPalette.semanticCyan(isDark: isDark)
        case "failed", "error": return FlexokiPalette.semanticRed(isDark: isDark)
        default: return .secondary
        }
    }
}
