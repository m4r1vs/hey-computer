import AppKit
import SwiftUI
import ViewerLook
import ViewerShared

/// The face in the menu bar, as the prompt sees it.
@MainActor
protocol MenuBarFace: AnyObject {
    /// Its middle, or where it would be if the menu bar of this screen had it.
    func place(on screen: NSScreen) -> CGPoint
    /// Whether the items beside it are white, which goes by the picture behind the menu bar.
    var isDark: Bool { get }
    /// False while the face is in the prompt: there is only one.
    var hasFace: Bool { get set }
}

/// Computer's face in the menu bar, in the color of the other items. It thinks while Computer works, and if
/// Computer needs the user its brows go up and there is a dot beside it.
///
/// A click opens the window, and one with the other button asks something.
@MainActor
final class MenuBarItem: NSObject, MenuBarFace {
    private let item = NSStatusBar.system.statusItem(withLength: 34)
    private let appState: AppState
    private let open: (OpenRequest) -> Void
    private lazy var face = SmallFace(size: 27) { [weak self] in self?.draw() }

    init(appState: AppState, open: @escaping (OpenRequest) -> Void) {
        (self.appState, self.open) = (appState, open)
        super.init()
        item.button?.target = self
        item.button?.action = #selector(press)
        item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
        item.button?.setAccessibilityLabel(appState.copy.brand.app)
        follow()
        observeTheScreen()
    }

    var hasFace = true {
        didSet {
            guard hasFace != oldValue else { return }
            live()
            draw()
        }
    }

    private func live() { if hasFace, !isLocked, !isAsleep { face.start() } else { face.stop() } }

    // MARK: A screen that nobody sees

    private var isLocked = false { didSet { live() } }
    private var isAsleep = false { didSet { live() } }

    private func observeTheScreen() {
        let screens = NSWorkspace.shared.notificationCenter, everywhere = DistributedNotificationCenter.default()
        screens.addObserver(self, selector: #selector(sleeps), name: NSWorkspace.screensDidSleepNotification, object: nil)
        screens.addObserver(self, selector: #selector(wakes), name: NSWorkspace.screensDidWakeNotification, object: nil)
        // Else an app that is not in front may get them late.
        everywhere.addObserver(
            self, selector: #selector(locks), name: .init("com.apple.screenIsLocked"), object: nil, suspensionBehavior: .deliverImmediately
        )
        everywhere.addObserver(
            self, selector: #selector(unlocks), name: .init("com.apple.screenIsUnlocked"), object: nil, suspensionBehavior: .deliverImmediately
        )
    }

    @objc private func sleeps() { isAsleep = true }
    @objc private func wakes() { isAsleep = false }
    @objc private func locks() { isLocked = true }
    @objc private func unlocks() { isLocked = false }

    /// What is open stays as it is. Only a window that is not there and would be empty goes on where it was last.
    @objc private func press() {
        open(NSApp.currentEvent?.type == .rightMouseUp
            ? OpenRequest(ask: true) : OpenRequest(resume: appState.showsList && !appState.isWindowVisible))
    }

    private var shown: (needs: Int, works: Bool)?

    /// Shows what the status says, now and after each change.
    private func follow() {
        let (needs, works) = withObservationTracking {
            (appState.status.pendingQuestionsCount, !appState.status.activeThreads.isEmpty)
        } onChange: { [weak self] in
            Task { @MainActor in self?.follow() }
        }
        // The status comes every few seconds, mostly with no news.
        if let shown, shown == (needs, works) { return }
        shown = (needs, works)
        needsUser = needs > 0
        face.mood = needsUser ? .asking : works ? .thinking : .calm
        let copy = appState.copy
        item.button?.toolTip = needs == 0
            ? works ? "\(copy.brand.app)\n\(copy.list.running)" : copy.brand.app
            : "\(copy.brand.app)\n\(needs == 1 ? copy.list.needsInput : copy.list.needInput.replacingOccurrences(of: "{n}", with: "\(needs)"))"
        draw()
    }

    private var needsUser = false

    private func draw() {
        item.button?.image = Self.picture(hasFace ? face.eyes : nil, needsUser: needsUser)
    }

    /// Drawn in the colors of the menu bar, which are those of the picture behind it, and on whatever thread the
    /// system likes.
    nonisolated static func picture(_ eyes: CGPath?, needsUser: Bool) -> NSImage {
        let size = NSSize(width: 30, height: 22)
        return NSImage(size: size, flipped: true) { _ in
            guard let context = NSGraphicsContext.current?.cgContext else { return false }
            let isDark = NSAppearance.currentDrawing().bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            if let eyes {
                context.saveGState()
                context.translateBy(x: size.width / 2, y: size.height / 2 + 1)
                context.addPath(eyes)
                context.setFillColor(NSColor.labelColor.cgColor)
                context.fillPath()
                context.restoreGState()
            }
            if needsUser {
                context.setFillColor(NSColor(NeedsYouColors.colors(isDark ? .dark : .light).sign).cgColor)
                context.fillEllipse(in: CGRect(x: size.width - 7, y: 1, width: 6, height: 6))
            }
            return true
        }
    }

    var isDark: Bool { item.button?.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua }

    func place(on screen: NSScreen) -> CGPoint {
        // It is drawn a little below the middle, and moves when other items come and go, and is nowhere for a moment after the start.
        let top = screen.frame.maxY, bar = max(24, top - screen.visibleFrame.maxY), y = top - bar / 2 - 1
        if let button = item.button, let window = button.window, let home = window.screen, window.frame.maxY > home.frame.maxY - bar - 1,
           window.frame.minX >= (home.auxiliaryTopRightArea ?? home.frame).minX
        {
            // The menu bar of each screen has the same items at the right.
            return CGPoint(x: screen.frame.maxX - (home.frame.maxX - window.frame.midX), y: y)
        }
        // There is no room for it beside the notch.
        return CGPoint(x: screen.frame.midX, y: y)
    }
}
