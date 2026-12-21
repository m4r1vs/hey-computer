import SwiftUI

public struct FloatingFindBar: View {
    @Bindable var appState: AppState
    let router: CanvasBridgeRouter
    let onClose: () -> Void

    @FocusState private var isSearchFocused: Bool
    @Environment(\.colorScheme) private var colorScheme
    @State private var searchTask: Task<Void, Never>?

    public init(
        appState: AppState,
        router: CanvasBridgeRouter,
        onClose: @escaping () -> Void
    ) {
        self.appState = appState
        self.router = router
        self.onClose = onClose
    }

    private var borderColor: Color {
        FlexokiPalette.subtleBorder(isDark: colorScheme == .dark)
    }

    public var body: some View {
        GlassEffectContainer(spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(.secondary)

                TextField("Find in page…", text: $appState.findQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: 13))
                    .frame(width: 190)
                    .focused($isSearchFocused)
                    .onSubmit {
                        triggerFind(backwards: false)
                    }
                    .onKeyPress(.return, phases: .down) { press in
                        if press.modifiers.contains(.shift) {
                            triggerFind(backwards: true)
                            return .handled
                        }
                        return .ignored
                    }
                    .onKeyPress(.escape) {
                        closeFind()
                        return .handled
                    }

                if !appState.findQuery.isEmpty {
                    if router.lastFindMatched == false {
                        Text("0 matches")
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(FlexokiPalette.semanticRed(isDark: colorScheme == .dark))
                            .fixedSize()
                    }

                    Button {
                        appState.findQuery = ""
                        router.clearFind(selectedTab: appState.selectedTab)
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .help("Clear search")
                }

                Divider()
                    .frame(height: 14)

                Button {
                    triggerFind(backwards: true)
                } label: {
                    Image(systemName: "chevron.up")
                        .font(.system(size: 11.5, weight: .semibold))
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(appState.findQuery.isEmpty)
                .help("Previous Match (⇧↩)")

                Button {
                    triggerFind(backwards: false)
                } label: {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 11.5, weight: .semibold))
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(appState.findQuery.isEmpty)
                .help("Next Match (↩)")

                Button {
                    closeFind()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Close Find (Esc)")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .glassEffect(.regular, in: .capsule)
            .overlay(
                Capsule()
                    .stroke(borderColor, lineWidth: 1)
            )
            .shadow(color: .black.opacity(colorScheme == .dark ? 0.32 : 0.10), radius: 14, y: 6)
        }
        .onAppear {
            isSearchFocused = true
            if !appState.findQuery.isEmpty {
                triggerFind(backwards: false)
            }
        }
        .onChange(of: appState.findQuery) { _, newValue in
            searchTask?.cancel()
            if newValue.isEmpty {
                router.clearFind(selectedTab: appState.selectedTab)
                return
            }
            searchTask = Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(120))
                guard !Task.isCancelled else { return }
                _ = await router.find(query: newValue, backwards: false, selectedTab: appState.selectedTab)
            }
        }
        .onDisappear {
            searchTask?.cancel()
            searchTask = nil
        }
    }

    private func triggerFind(backwards: Bool) {
        let query = appState.findQuery
        guard !query.isEmpty else { return }
        Task { @MainActor in
            _ = await router.find(query: query, backwards: backwards, selectedTab: appState.selectedTab)
        }
    }

    private func closeFind() {
        searchTask?.cancel()
        router.clearFind(selectedTab: appState.selectedTab)
        onClose()
    }
}
