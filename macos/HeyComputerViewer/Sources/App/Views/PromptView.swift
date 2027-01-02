import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerLook
import ViewerShared

/// The composer and the answer that comes out of it.
struct PromptView: View {
    /// Room for the shadows.
    static let margin: CGFloat = 40
    /// Above the answer, from where the face jumps.
    static let roof: CGFloat = 86
    private static let gap = ConversationView.composerGap
    /// Of the composer. See `SheetStack.inset` for the answer above it.
    static let width: CGFloat = 755
    /// What the answer reaches below the composer, which is always higher.
    static let underlap: CGFloat = 64

    @Bindable var appState: AppState
    let scene: PromptScene

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isPointedAt = false
    @State private var composerHeight = ComposerHeight(whole: 80)

    private var isDark: Bool { colorScheme == .dark }
    /// What was sent can have no words, and there is nothing of its answer yet.
    private var showsAnswer: Bool { scene.isOpen && appState.hasThread && appState.pageHeight > 0 }

    private var stage: ComposerStage { scene.stage }

    private var heard: Heard? {
        if let word = scene.word { return Heard(final: word, isOver: true, isWord: true) }
        guard scene.hears, let hold = appState.voice?.hold else { return nil }
        // All of them in the end, and better than what was there while they were said.
        if case .text(let text) = hold.phase { return Heard(final: text, isOver: true) }
        return Heard(final: hold.final, live: hold.live, isOver: !hold.isHeld)
    }

    var body: some View {
        GeometryReader { window in
            prompt(in: CGSize(width: window.size.width, height: window.size.height - scene.roof)).padding(.top, scene.roof)
                // Not the drop, nor what is on its way back.
                .allowsHitTesting(scene.isOpen)
        }
        .onAppear { appState.conversation.view.onAnswerTop = { [stage] in stage.sheetTop = $0 } }
        .onChange(of: colorScheme) { _, scheme in
            appState.themeManager.syncSystemColorScheme(scheme)
        }
        .themeColor(appState.themeManager.accent)
    }

    private func prompt(in space: CGSize) -> some View {
            let limit = space.height - Self.roof - Self.margin - Self.gap - composerHeight.whole
            let page = min(appState.pageHeight, limit)
            let rest = showsAnswer ? page + Self.gap : 0
            // By changes on a card it grows only down where there is room, or the next row to tick would go
            // away under the mouse.
            let lowest = max(Self.roof, space.height - Self.margin - composerHeight.whole - rest)
            let top = min(lowest, Self.top(of: composerHeight.plain + rest, in: space.height))
            // Where the drop goes. What folds away first is not there any more then.
            let field = CGRect(
                x: (space.width - Self.width) / 2, y: scene.roof + top, width: Self.width, height: composerHeight.whole
            )
            return VStack(spacing: Self.gap) {
                // The answer takes the place of the composer and pushes it down.
                FloatingComposerView(appState: appState, stage: stage, heard: heard) { composerHeight = $0 }
                    .background(Paper(way: stage.way, color: FlexokiPalette.paperBackground(isDark: isDark).opacity(0.35)))
                    // What changes inside moves along with it.
                    .geometryGroup()
                    .padding(.top, showsAnswer ? page + Self.gap : 0)
                    .background(alignment: .top) {
                        answer(height: showsAnswer ? page : composerHeight.whole, limit: limit)
                            // Ahead of the movement: there is no hole while the composer leaves.
                            .animation(.easeOut(duration: 0.1).speed(Motion.speed)) { $0.opacity(showsAnswer ? 1 : 0) }
                            .allowsHitTesting(showsAnswer)
                            .accessibilityHidden(!showsAnswer)
                    }
                    // Behind the answer as well, over whose edge it looks.
                    .background { ComposerFace(stage, accent: appState.themeManager.accent, isOnPaper: false).padding(.top, -WaveBar.room) }
                    .onChange(of: showsAnswer ? page + Self.gap : nil, initial: true) { stage.pageHeight = $1 }
                    .padding(.top, top)
                    .animation(reduceMotion ? nil : .spring(duration: 0.45, bounce: 0.12).speed(Motion.speed), value: showsAnswer)
                    .animation(reduceMotion ? nil : .smooth(duration: 0.3).speed(Motion.speed), value: page)
                    // The drop grows with its words, and does not look for another place meanwhile.
                    .animation(reduceMotion || !scene.isOpen ? nil : .smooth(duration: 0.3).speed(Motion.speed), value: top)
                if scene.isOpen { notice }
                Spacer(minLength: 0)
            }
            .padding([.horizontal, .bottom], Self.margin)
            .frame(width: Self.width + 2 * Self.margin)
            .frame(width: space.width)
            .onChange(of: field, initial: true) { place($1) }
            .onChange(of: scene.icon) { place(field) }
    }

    private func place(_ field: CGRect) { stage.setPlaces(icon: scene.icon, roof: scene.roof, field: field) }

    /// Where it begins: as high as the picker of DarwinShims, which opens with the neighboring keys
    /// (`SessionManager.updatePanelGeometry`). What is too high for that is in the middle of the screen,
    /// and grows up as well as down.
    static func top(of height: CGFloat, in space: CGFloat) -> CGFloat {
        let picker: CGFloat = 420
        return max(roof, min((space - picker) * 0.35, (space - height) / 2))
    }

    /// Always there, because a page takes longer to load than an answer may take to begin.
    ///
    /// It has no surface of its own: each answer lies on a sheet of glass, together with its cards. The
    /// page has all the height there is, and the composer uncovers it. A page that grew with the answer
    /// would scroll with each new line and back again.
    private func answer(height: CGFloat, limit: CGFloat) -> some View {
        ConversationHost(model: appState.conversation, topInset: 18, bottomInset: 14, changesHeight: composerHeight.changes)
            .frame(width: Self.width + 2 * SheetShadows.margin, height: SheetShadows.margin + limit + Self.underlap)
            .frame(height: SheetShadows.margin + height + Self.underlap, alignment: .top)
            .clipped()
            .padding([.horizontal, .top], -SheetShadows.margin)
            .background(alignment: .top) {
                ConversationShadows(model: appState.conversation)
                    .frame(height: limit + Self.underlap + 2 * SheetShadows.margin)
                    .padding(-SheetShadows.margin)
                    .allowsHitTesting(false)
            }
            // A long thread scrolls below it.
            .overlay(alignment: .topLeading) { openInWindow.padding(12).opacity(isPointedAt ? 1 : 0) }
            .onHover { isPointedAt = $0 }
            .animation(.easeOut(duration: 0.15).speed(Motion.speed), value: isPointedAt)
            .frame(maxWidth: Self.width)
    }

    private var openInWindow: some View {
        let turnId = appState.selectedTurnId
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
        .help("\(appState.copy.action.openInApp) (⌘O)")
        .disabled(turnId == nil)
    }

    @ViewBuilder
    private var notice: some View {
        if let toast = appState.toasts.last {
            Text(toast.message)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(toast.kind == .error ? Color.failure.forWords : .secondary)
                .lineLimit(2)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(FlexokiPalette.cardSurface(isDark: isDark).opacity(0.92), in: .capsule)
        }
    }
}

/// Keeps text readable over an app of the other appearance, and lets its colors through.
private struct Paper: View {
    let way: Way
    let color: Color

    var body: some View { way.shape.fill(color) }
}

/// What an answer and its question lie on, as the composer does.
struct AnswerSheet: View {
    let surface: SheetSurface
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.accessibilityReduceTransparency) private var isOpaque

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: surface.radius)
        let isDark = colorScheme == .dark
        let paper = FlexokiPalette.paperBackground(isDark: isDark)
        if isOpaque || contrast == .increased {
            shape.fill(surface == .question ? NeedsYouColors.colors(colorScheme).paper : paper)
                .strokeBorder(.primary.opacity(contrast == .increased ? 0.6 : 0.15))
        } else {
            Color.clear
                .background(surface == .question ? NeedsYouColors.colors(colorScheme).tint : .clear, in: shape)
                .background(.black.opacity(isDark ? 0.3 : 0), in: shape)
                .glassEffect(.regular, in: shape)
                // The text of an answer below would be seen through a bubble.
                .background(paper.opacity(surface == .bubble ? 0.7 : 0.35), in: shape)
        }
    }
}
