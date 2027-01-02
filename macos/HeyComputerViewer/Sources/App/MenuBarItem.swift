import AppKit
import SwiftUI
import ViewerLook
import ViewerShared

/// The face in the menu bar, as the prompt sees it.
@MainActor
protocol MenuBarFace: AnyObject {
    /// Its middle, or where it would be if the menu bar of this screen had it.
    func place(on screen: NSScreen) -> CGPoint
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
        draw()
    }

    var hasFace = true {
        didSet {
            guard hasFace != oldValue else { return }
            if hasFace { face.start() } else { face.stop() }
            draw()
        }
    }

    @objc private func press() {
        open(NSApp.currentEvent?.type == .rightMouseUp ? OpenRequest(ask: true) : OpenRequest(resume: true))
    }

    /// Shows what the status says, now and after each change.
    private func follow() {
        let (needs, works) = withObservationTracking {
            (appState.status.pendingQuestionsCount, !appState.status.activeThreads.isEmpty)
        } onChange: { [weak self] in
            Task { @MainActor in self?.follow() }
        }
        needsUser = needs > 0
        face.mood = needsUser ? .asking : works ? .thinking : .calm
        let copy = appState.copy
        item.button?.toolTip = needs == 0
            ? works ? "\(copy.brand.app)\n\(copy.list.running)" : copy.brand.app
            : "\(copy.brand.app)\n\(needs == 1 ? copy.list.needsInput : copy.list.needInput.replacingOccurrences(of: "{n}", with: "\(needs)"))"
        draw()
    }

    private var needsUser = false { didSet { if needsUser != oldValue { draw() } } }

    private func draw() {
        item.button?.image = Self.picture(hasFace ? face.eyes : nil, needsUser: needsUser)
    }

    /// Drawn in the colors of the menu bar, which are those of the picture behind it.
    static func picture(_ eyes: CGPath?, needsUser: Bool) -> NSImage {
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
