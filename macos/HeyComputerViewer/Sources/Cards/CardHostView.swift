import AppKit
import Observation
import SwiftUI
import ViewerShared

/// Shows one card in the native scroller. This is what `ViewerCards` is used through.
///
/// - **Frame and height** are as with `MarkdownPartView`: the owner gives a frame
///   with the height it remembers, or that `height(forWidth:)` tells, and changes it
///   when `onHeight` says so, in one transaction with all that moves with it. A card
///   changes its height at once and never in an animation. It is drawn from the top,
///   so a frame that is too high for a moment only leaves room below.
/// - **No pool.** A card costs little, but not nothing: mount it near the visible
///   area and let it go with its view. What the reader has done is in `CardInput`,
///   which the owner keeps in one `CardInputs`, by turn and card id. While a turn has
///   no id yet, use `.local`, set `hasTurnID` to false, and call `move` once it has.
/// - **Call `show`** for every new copy of the card and every change of what is
///   around it: an answer begins or ends, a newer card of the same `group` comes, the
///   accent changes. Calls that change nothing cost nothing.
/// - **`perform`** gets every action, and may take its time:
///   - `.prompt`: send the text as a message.
///   - `.compose`: put the text into the composer, `hint` as its placeholder. Send nothing.
///     The text names what the reader has changed on the card.
///   - `.url`: open it in the browser. It is https.
///   - `.submit`, `.host`: `CardPress(request, on: widget, turn: id)`, sent as the
///     bridge command `CardPress.command` with its `fields`. `CardReply` reads the
///     reply; return its `result`. If it `started` a turn, the reply is like that of
///     `ask`, and the stream follows.
///
///   Until this returns, the control is locked, and with it all controls of the card
///   that start a turn. `isAnswering` does that for the other cards, so set it as
///   soon as a message is on its way, not only when the answer begins.
///   `.refused` shows its text on the card and takes the change back. If an answer
///   brings new cards, replace those of the turn first and return `.accepted` then.
/// - **The wheel** goes on to the scroller around: nothing in a card scrolls.
@MainActor
public final class CardHostView: NSView {
    /// From the edge of a card to its words.
    public static let padding = CardMetrics.padding

    @MainActor @Observable
    final class Model {
        var card: Card?
        var isSuperseded = false
        var abilities = CardAbilities()
        var accent = Color.accentColor
        var isOnSheet = false
        @ObservationIgnored var onHeight: ((CGFloat) -> Void)?
    }

    struct Root: View {
        let model: Model
        let input: CardInput
        let copy: SharedCopy.Card
        let code: CodeColors
        let image: CardImage
        let perform: CardPerform

        var body: some View {
            if let card = model.card {
                CardView(
                    card: card, input: input, isSuperseded: model.isSuperseded, abilities: model.abilities, copy: copy,
                    image: image, perform: perform
                )
                .cardAccent(model.accent)
                .environment(\.isOnSheet, model.isOnSheet)
                .environment(\.codeColors, code)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { model.onHeight?($0.rounded(.up)) }
                .frame(maxHeight: .infinity, alignment: .top)
            }
        }
    }

    /// The card is not as high as the frame.
    public var onHeight: ((CGFloat) -> Void)?

    private var told: CGFloat?
    let model = Model()
    let root: Root
    private let host: NSHostingView<Root>

    public init(
        input: CardInput, copy: SharedCopy.Card, code: CodeColors, image: @escaping CardImage, perform: @escaping CardPerform
    ) {
        root = Root(model: model, input: input, copy: copy, code: code, image: image, perform: perform)
        host = NSHostingView(rootView: root)
        // The frame is the owner's, and the window's toolbar no reason to move inside of it.
        host.sizingOptions = []
        host.safeAreaRegions = []
        super.init(frame: .zero)
        addSubview(host)
        model.onHeight = { [weak self] height in
            guard let self, self.bounds.width > 0 else { return }
            // The owner may not have come to what was told last: a switch is higher in
            // its first layout, and right in the next one.
            guard abs(height - self.bounds.height) > 0.01 || abs(height - (self.told ?? height)) > 0.01 else { return }
            self.told = height
            self.onHeight?(height)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("never in a nib") }

    override public var isFlipped: Bool { true }

    override public func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        host.frame = bounds
    }

    public func show(_ card: Card, isSuperseded: Bool = false, abilities: CardAbilities, accent: Color, isOnSheet: Bool = false) {
        if model.card != card {
            let old = model.card
            model.card = card
            root.input.cardChanged(to: card, from: old)
        }
        if model.isSuperseded != isSuperseded { model.isSuperseded = isSuperseded }
        if model.abilities != abilities { model.abilities = abilities }
        if model.accent != accent { model.accent = accent }
        if model.isOnSheet != isOnSheet { model.isOnSheet = isOnSheet }
    }

    /// Controls are higher outside of a window than in one.
    private static let measure = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)

    /// False if no other day than the card's own was looked at.
    public func showOwnPage() -> Bool { model.card.map(root.input.showOwnPage) ?? false }

    /// Lays the whole card out, in a window that is never shown: for a card that has
    /// no remembered height.
    public func height(forWidth width: CGFloat) -> CGFloat {
        guard let card = model.card else { return 0 }
        let view = CardView(
            card: card, input: root.input, isSuperseded: model.isSuperseded, abilities: model.abilities,
            copy: root.copy, perform: root.perform
        )
        let host = NSHostingView(rootView: view.frame(width: width).environment(\.isOnSheet, model.isOnSheet))
        host.safeAreaRegions = []
        // The head of a card is not as high on a dark one, and the app can be dark on a light system.
        Self.measure.appearance = effectiveAppearance
        Self.measure.contentView = host
        defer { Self.measure.contentView = nil }
        host.layoutSubtreeIfNeeded()
        return host.fittingSize.height.rounded(.up)
    }
}
