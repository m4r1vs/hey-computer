import AppKit
import SwiftUI
import ViewerShared

/// One card. It is as high as it needs to be for the width it is given, and takes
/// its accent from `cardAccent`.
public struct CardView: View {
    private let card: Card
    private let plan: CardPlan
    private let context: CardScope
    private let copy: SharedCopy.Card
    /// What the card begins with, or its cover.
    @State private var picture: CardPicture?
    /// Of the head without one: that too comes up on the one before.
    @State private var bareOrder = 0
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isOnSheet) private var isOnSheet
    /// There is no answer yet about a picture.
    @State private var isWaiting: Bool

    /// `image` gives the picture at an address. Without `image`, none is asked for, and the card has the
    /// room for it: that is how high it is.
    public init(
        card: Card,
        input: CardInput,
        isSuperseded: Bool = false,
        abilities: CardAbilities,
        copy: SharedCopy.Card,
        image: CardImage? = nil,
        perform: @escaping CardPerform
    ) {
        self.card = card
        self.copy = copy
        plan = CardPlan(card)
        context = CardScope(
            card: card, input: input, copy: copy,
            standing: CardStanding(isActive: card.isActive, isSuperseded: isSuperseded),
            abilities: abilities, prominent: plan.prominent, image: image, perform: perform
        )
        let wanted = Self.wanted(plan, input.cover(of: card), of: card)
        let picture = wanted.flatMap(Self.known)
        _picture = State(initialValue: picture)
        _isWaiting = State(initialValue: Self.isWaiting(wanted, picture))
    }

    /// The picture that gives the card its colors: the first of these that can be had, and until it is
    /// there the one after it.
    private struct Wanted: Equatable {
        var addresses: [String]
        var size: PictureSize
    }

    private static func wanted(_ plan: CardPlan, _ cover: CardNode.Cover?, of card: Card) -> Wanted? {
        if let addresses = cover?.addresses(in: card) { return addresses.isEmpty ? nil : Wanted(addresses: addresses, size: .head) }
        if let hero = plan.hero { return Wanted(addresses: [hero.url], size: .hero) }
        return plan.headline?.image.map { Wanted(addresses: [$0.url], size: .cover) }
    }

    private static func known(_ wanted: Wanted) -> CardPicture? {
        let known = wanted.addresses.compactMap { CardPicture(known: $0, wanted.size) }
        return known.first { $0.image != nil } ?? known.first
    }

    private static func isWaiting(_ wanted: Wanted?, _ picture: CardPicture?) -> Bool {
        guard let wanted, picture?.image == nil else { return false }
        return wanted.addresses.contains { !CardPicture.lacking.contains($0) }
    }

    public var body: some View {
        content
            .environment(\.card, context)
            .frame(maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            // The height has to be right at once, for the conversation to stay in place.
            .transaction { $0.animation = nil }
    }

    private var content: some View {
        let own = context.input.cover(of: card), wanted = Self.wanted(plan, own, of: card)
        // A photo that cannot be had leaves no room: it is a card without one then.
        let isWithout = own?.isOnPicture == false && picture == nil && !isWaiting
        let cover = isWithout ? own?.withoutPhoto : own
        // A head without a picture is in the theme color too, also if there should have been one.
        let isDrawn = cover != nil && (cover?.isDrawn == true || picture == nil && !isWaiting)
        return VStack(alignment: .leading, spacing: 0) { inside(cover, isWithout ? card.covers.map(\.withoutPhoto) : card.covers) }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background { CardBackdrop(picture: picture, hasHero: plan.hero != nil, isWaiting: isWaiting && cover != nil, isDrawn: isDrawn, order: order) }
            .task(id: wanted) { await load(wanted) }
    }

    private func load(_ wanted: Wanted?) async {
        guard context.image != nil else { return }
        let known = wanted.flatMap(Self.known)
        // The head keeps the one before until there is another.
        if known?.image != nil || !plan.hasCover || wanted == nil, known?.url != picture?.url || known?.image !== picture?.image {
            show(known)
        }
        isWaiting = Self.isWaiting(wanted, known)
        var addresses = wanted?.addresses ?? [], isThere = false
        // A photo can take long. A scene is a file of the app, so it is there first and in its place.
        if known?.image == nil || known?.url != addresses.first { addresses.reverse() } else { addresses = [addresses[0]] }
        for address in addresses {
            guard let image = await context.picture(address, wanted?.size ?? .hero) else {
                if !Task.isCancelled { CardPicture.lacking.insert(address) }
                continue
            }
            let loaded = await CardPicture(image, of: address)
            guard !Task.isCancelled else { return }
            CardPicture.lacking.remove(address)
            show(loaded)
            isThere = true
            isWaiting = false
        }
        guard !Task.isCancelled else { return }
        if plan.hasCover, !isThere { show(nil) }
        isWaiting = false
    }

    private var order: Int { picture?.order ?? bareOrder }

    private func show(_ new: CardPicture?) {
        picture = new
        if new == nil { bareOrder = CardPicture.next() }
    }

    @ViewBuilder private func inside(_ cover: CardNode.Cover?, _ others: [CardNode.Cover]) -> some View {
        if let cover {
            CoverView(cover: cover, others: others, photo: cover.photo(in: card), picture: picture, order: order) { standing }
        }
        if let hero = plan.hero {
            PictureButton(url: hero.url, alt: hero.alt, image: picture?.image) {
                HeroSpace(behindTitle: isOnSheet ? -18 : HeroSpace.behindTitle) {
                    if picture?.image == nil { Image(systemName: "photo").font(.largeTitle).foregroundStyle(.tertiary) }
                }
            }
        }
        if plan.hasCover, plan.blocks.isEmpty, context.input.problem == nil {
            // Only the head. A tile has the same rim all around, and its figures have room below them.
            Color.clear.frame(height: cover?.figures.isEmpty == false ? CardMetrics.padding : CoverMetrics.rim)
        } else {
            rest(cover)
        }
    }

    private func rest(_ cover: CardNode.Cover?) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            if let headline = plan.headline {
                HeadlineLayout {
                    if let image = headline.image {
                        ImageView(url: image.url, alt: image.alt, isCover: true)
                            .shadow(color: .black.opacity(0.24), radius: 12, y: 5)
                            .layoutValue(key: IsCover.self, value: true)
                    }
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            Text(card.title).font(.subheadline.weight(.medium)).foregroundStyle(.smallPrint)
                            Spacer(minLength: 0)
                            standing
                        }
                        Text(headline.title).font(.title.weight(.semibold))
                        if let note = headline.note { Text(note).font(.title3).foregroundStyle(.smallPrint) }
                        if let subtitle = card.subtitle { Text(subtitle).font(.callout).foregroundStyle(.smallPrint) }
                    }
                    BlocksView(blocks: plan.blocks)
                }
            } else if plan.hasCover {
                BlocksView(blocks: plan.blocks)
            } else {
                header
                if !plan.blocks.isEmpty { BlocksView(blocks: plan.blocks, isWholeCard: true) }
            }
            if let problem = context.input.problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.bad.textColor ?? .red).font(.callout)
            }
        }
        .padding(padding)
        .padding(.top, plan.hasCover ? 12 : plan.hero == nil ? 2 : -padding)
    }

    private var padding: CGFloat { plan.headline == nil || isOnSheet ? CardMetrics.padding : CardMetrics.coverPadding }

    private var header: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(card.title).font(.title2.weight(.semibold))
                Spacer(minLength: 0)
                standing.foregroundStyle(.smallPrint)
                if let count = plan.count { CountView(count: count) }
            }
            if let subtitle = card.subtitle {
                Text(subtitle).foregroundStyle(.smallPrint)
            }
        }
    }

    @ViewBuilder private var standing: some View {
        switch context.standing {
        case .live: EmptyView()
        case .done: Label(copy.done, systemImage: "checkmark.circle").font(.callout)
        case .superseded: Label(copy.superseded, systemImage: "clock.arrow.circlepath").font(.callout)
        }
    }
}

/// Never more than a picture: whoever gives it has loaded it from an https address,
/// or from the app's own scenes, and has limited how much that may be. See `CardImageLoader`.
public typealias CardImage = @MainActor (URL) async -> NSImage?

/// What the views of a card share.
@MainActor
struct CardScope {
    let card: Card
    let input: CardInput
    let copy: SharedCopy.Card
    let standing: CardStanding
    let abilities: CardAbilities
    let prominent: String?
    let image: CardImage?
    let perform: CardPerform

    func value(_ control: CardNode) -> InputValue? {
        input.value(of: control, in: card)
    }

    func text(of count: CardNode.Count) -> String {
        card.text(of: count, with: input.values(in: card))
    }

    func canChange(_ control: CardNode) -> Bool {
        CardAccess.canChange(control, standing, abilities) && !input.isLocked(control)
    }

    func access(_ action: CardAction?) -> CardAccess {
        CardAccess(action, standing, abilities)
    }

    func canRun(_ control: CardNode) -> Bool {
        access(control.action) == .ready && !input.isLocked(control)
    }

    func hold(_ value: InputValue, of control: CardNode) {
        if canChange(control) { input.set(value, of: control, in: card) }
    }

    func run(_ control: CardNode) {
        if canRun(control) { input.run(control, in: card, copy: copy, perform: perform) }
    }

    /// For what is a link itself and no control.
    func open(_ link: String) {
        guard access(.url(link)) == .ready else { return }
        Task { _ = await perform(CardRequest(control: nil, action: .url(link), values: [:])) }
    }

    /// For an input that acts as soon as it is changed.
    func change(_ value: InputValue, of control: CardNode) {
        hold(value, of: control)
        run(control)
    }
}

extension EnvironmentValues {
    @Entry var card: CardScope?
    @Entry public var codeColors = CodeColors()
}

extension View {
    /// Short and beside the point: a time, a count, a state.
    func cardMeta() -> some View {
        font(.callout).monospacedDigit().foregroundStyle(.smallPrint)
    }
}

struct CountView: View {
    let count: CardNode.Count
    @Environment(\.card) private var card

    var body: some View {
        Text(card?.text(of: count) ?? "").cardMeta()
    }
}
