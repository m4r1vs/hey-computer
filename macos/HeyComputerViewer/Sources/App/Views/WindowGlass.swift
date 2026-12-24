import AppKit
import SwiftUI

/// The page behind everything in the window: the blurred desktop under the color of a Ghostty
/// window. Material and opacity are those of the Obsidian theme on macOS. The web canvas is clear
/// and counts on it (`[data-glass]` in `viewer.css`).
struct WindowGlass: View {
    let isDark: Bool

    var body: some View {
        ZStack {
            BehindWindowBlur()
            FlexokiPalette.paperBackground(isDark: isDark).opacity(0.85)
        }
    }
}

private struct BehindWindowBlur: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .sidebar
        view.blendingMode = .behindWindow
        view.state = .followsWindowActiveState
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {}
}
