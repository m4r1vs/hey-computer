import SwiftUI
import ViewerShared

/// The composer and the answer that comes out of it.
struct PromptView: View {
    /// Room for the shadows.
    static let margin: CGFloat = 40
    private static let gap: CGFloat = 10

    @Bindable var appState: AppState
    let router: CanvasBridgeRouter
    let presentation: PromptPresentation

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var waveMotion: WaveMotion?
    @State private var isPointedAt = false
    @State private var composerHeight: CGFloat = 80

    private var isDark: Bool { colorScheme == .dark }
    private var showsAnswer: Bool { presentation.isOpen && appState.hasThread }

    var body: some View {
        GeometryReader { space in
            // At first the page knows only that there will be a few lines.
            let limit = space.size.height - 2 * Self.margin - Self.gap - composerHeight
            let page = min(max(appState.pageHeight, 110), limit)
            VStack(spacing: Self.gap) {
                // The upper edge stays where it is. The answer takes the place of the composer and
                // pushes it down.
                FloatingComposerView(appState: appState) { composerHeight = $0 }
                    .background {
                        if let waveMotion {
                            GlassWave(
                                motion: waveMotion, palette: appState.themeManager.effectivePalette,
                                isWorking: appState.isWorking, stepCount: appState.stepCount
                            )
                                .padding(1)
                        }
                    }
                    .background(paper)
                    // What changes inside moves along with it.
                    .geometryGroup()
                    .padding(.top, showsAnswer ? page + Self.gap : 0)
                    .background(alignment: .top) {
                        answer(height: showsAnswer ? page : composerHeight, limit: limit)
                            // Ahead of the movement: there is no hole while the composer leaves.
                            .animation(.easeOut(duration: 0.1)) { $0.opacity(showsAnswer ? 1 : 0) }
                            .allowsHitTesting(showsAnswer)
                            .accessibilityHidden(!showsAnswer)
                    }
                    .animation(reduceMotion ? nil : .spring(duration: 0.45, bounce: 0.12), value: showsAnswer)
                    .animation(reduceMotion ? nil : .smooth(duration: 0.3), value: page)
                notice
                Spacer(minLength: 0)
            }
            .padding(Self.margin)
        }
        .scaleEffect(presentation.isOpen || reduceMotion ? 1 : 0.95, anchor: .top)
        .opacity(presentation.isOpen ? 1 : 0)
        .animation(.smooth(duration: PromptPresentation.fade), value: presentation.isOpen)
        .task {
            waveMotion = CanvasAssetResolver.turnLook(bootAssetsDir: appState.bootFlags.assetsDir)
                .flatMap { try? WaveMotion(turnLook: $0) }
        }
        .onChange(of: colorScheme) { _, scheme in
            appState.themeManager.syncSystemColorScheme(scheme)
        }
    }

    /// Always there, because a page takes longer to load than an answer may take to begin.
    ///
    /// The page has all the height there is, and the card uncovers it. A page that grew with the card
    /// would scroll with each new line and back again.
    private func answer(height: CGFloat, limit: CGFloat) -> some View {
        let shape = RoundedRectangle(cornerRadius: 24)
        return CanvasWebView(appState: appState, router: router, topInset: 18, bottomInset: 14)
            .frame(height: limit)
            .frame(height: height, alignment: .top)
            // A long thread scrolls below it.
            .overlay(alignment: .topLeading) { openInWindow.padding(12).opacity(isPointedAt ? 1 : 0) }
            .onHover { isPointedAt = $0 }
            .animation(.easeOut(duration: 0.15), value: isPointedAt)
            .frame(maxWidth: 740)
            .clipShape(shape)
            .background(.black.opacity(isDark ? 0.3 : 0), in: shape)
            .glassEffect(.regular, in: shape)
            .background(paper)
            .shadow(color: .black.opacity(isDark ? 0.34 : 0.10), radius: 20, y: 8)
    }

    /// Keeps text readable over an app of the other appearance, and lets its colors through.
    private var paper: some View {
        FlexokiPalette.paperBackground(isDark: isDark).opacity(0.35).clipShape(.rect(cornerRadius: 24))
    }

    private var openInWindow: some View {
        let turnId = appState.selectedTurnId ?? appState.streamingTurnId
        return Button {
            appState.onOpenInWindow?(OpenRequest(turnId: turnId))
        } label: {
            Image(systemName: "arrow.up.left.and.arrow.down.right")
                .font(.system(size: 11, weight: .semibold))
                .frame(width: 28, height: 28)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: .circle)
        .keyboardShortcut("o")
        .help("Open in the window (⌘O)")
        .disabled(turnId == nil)
    }

    @ViewBuilder
    private var notice: some View {
        if let toast = appState.toasts.last {
            Text(toast.message)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(toast.kind == .error ? FlexokiPalette.semanticRed(isDark: isDark) : .secondary)
                .lineLimit(2)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.92), in: .capsule)
        }
    }
}
