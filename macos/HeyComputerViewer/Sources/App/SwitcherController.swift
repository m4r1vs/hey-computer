import AppKit
import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerLook
import ViewerShared

/// The switcher without the window: the list of conversations over whatever is open. Called again, it goes away.
///
/// It takes the keyboard as the prompt does, and never makes this app the active one before a conversation is
/// chosen, which the window then shows.
@MainActor
final class SwitcherController {
    private let appState: AppState
    let picker: ConversationPicker
    private let presentation = PromptPresentation()
    private var panel: PromptPanel?
    private var focusLoss: (any NSObjectProtocol)?
    private var openedAt = Date.distantPast
    private var tookFocusBack = false
    private var refreshing: Task<Void, Never>?
    private let openInWindow: (OpenRequest) -> Void

    var isOpen: Bool { presentation.isOpen }

    /// `appState` is that of the window, which has the list already.
    init(appState: AppState, openInWindow: @escaping (OpenRequest) -> Void) {
        self.appState = appState
        self.openInWindow = openInWindow
        var open: (UInt64) -> Void = { _ in }
        picker = ConversationPicker(appState: appState, limit: 9) { open($0) }
        open = { [weak self] in
            self?.close()
            openInWindow(OpenRequest(turnId: $0))
        }
    }

    func toggle() {
        if isOpen { close() } else { open() }
    }

    func open() {
        let panel = panel ?? makePanel()
        if let frame = Self.frame() { panel.setFrame(frame, display: false) }
        picker.reset()
        presentation.isOpen = true
        openedAt = .now
        tookFocusBack = false
        panel.makeKeyAndOrderFront(nil)
        picker.focus()
        refreshing = Task { [weak self] in
            // Nothing says what has changed on another device.
            while !Task.isCancelled {
                await self?.appState.loadHistory(quietly: true)
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    func close() {
        guard isOpen else { return }
        refreshing?.cancel()
        presentation.isOpen = false
        let closing = presentation.closing
        Task {
            // Until it is out of sight.
            try? await Task.sleep(for: .seconds(PromptPresentation.fade))
            guard !presentation.isOpen, closing == presentation.closing else { return }
            panel?.orderOut(nil)
        }
    }

    private static func frame() -> NSRect? {
        let pointer = NSEvent.mouseLocation
        guard let room = (NSScreen.screens.first { NSMouseInRect(pointer, $0.frame, false) } ?? NSScreen.main)?.visibleFrame
        else { return nil }
        let width = PromptView.width + 2 * PromptView.margin
        return NSRect(x: (room.midX - width / 2).rounded(), y: room.minY, width: width, height: room.height)
    }

    private func closeUnlessFocused() {
        guard let panel, isOpen, !panel.isKeyWindow else { return }
        // See `PromptController`.
        if !tookFocusBack, Date.now.timeIntervalSince(openedAt) < 0.6 {
            tookFocusBack = true
            return panel.makeKeyAndOrderFront(nil)
        }
        close()
    }

    private func makePanel() -> PromptPanel {
        appState.themeManager.startObservingSystemAppearance()
        let panel = PromptPanel(title: appState.copy.list.all, onKey: { [weak self] event in
            guard let self, let press = self.picker.press(event) else { return false }
            if press == .escape { self.close() }
            return true
        })
        let host = NSHostingView(rootView: SwitcherOverlay(
            appState: appState, picker: picker, presentation: presentation,
            showAll: { [weak self] in
                self?.close()
                self?.openInWindow(OpenRequest(history: true))
            },
            close: { [weak self] in self?.close() }
        ))
        host.sizingOptions = []
        panel.contentView = host
        focusLoss = NotificationCenter.default.addObserver(
            forName: NSWindow.didResignKeyNotification, object: panel, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.closeUnlessFocused() }
        }
        self.panel = panel
        return panel
    }
}

/// The switcher where the prompt would be, with room for its shadow.
struct SwitcherOverlay: View {
    private static let top: CGFloat = 110

    let appState: AppState
    let picker: ConversationPicker
    let presentation: PromptPresentation
    let showAll: () -> Void
    let close: () -> Void

    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var isStill

    var body: some View {
        GeometryReader { space in
            SwitcherPanel(
                appState: appState, picker: picker, maxHeight: space.size.height - Self.top - PromptView.margin, showAll: showAll
            )
            .modifier(PaperGlass(shape: .rect(cornerRadius: SwitcherPanel.radius), isDark: scheme == .dark))
            .frame(width: PromptView.width)
            .scaleEffect(presentation.isOpen || isStill ? 1 : 0.95, anchor: .top)
            .padding(.top, Self.top)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .background {
                Button(action: close) { Color.clear.contentShape(.rect) }.buttonStyle(.plain).focusable(false).accessibilityHidden(true)
            }
        }
        .opacity(presentation.isOpen ? 1 : 0)
        .animation(.smooth(duration: PromptPresentation.fade), value: presentation.isOpen)
        .themeColor(appState.themeManager.accent)
    }
}

@MainActor
@Observable
final class PromptPresentation {
    static let fade = 0.22 / Motion.speed

    var isOpen = false {
        didSet { if !isOpen { closing += 1 } }
    }

    private(set) var closing = 0
}
