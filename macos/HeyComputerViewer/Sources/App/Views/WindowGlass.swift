import SwiftUI
import ViewerCards

/// The page behind everything in the window: the blurred desktop under the color of a Ghostty
/// window. Material and opacity are those of the Obsidian theme on macOS. The pages of the text are
/// clear and count on it (`[data-glass]` in `viewer.css`).
struct WindowGlass: View {
    let isDark: Bool

    var body: some View {
        ZStack {
            BehindWindow(.sidebar, state: .followsWindowActiveState)
            FlexokiPalette.paperBackground(isDark: isDark).opacity(0.8)
        }
    }
}
