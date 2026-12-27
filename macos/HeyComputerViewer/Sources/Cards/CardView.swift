import AppKit
import SwiftUI
import ViewerShared

/// One card. It is as high as it needs to be for the width it is given, and takes
/// its accent from `.tint`.
public struct CardView: View {
    private let card: Card
    private let plan: CardPlan
    private let context: CardScope
    private let copy: SharedCopy.Card

    /// `image` gives the picture at an address. Without one, a card shows a symbol in
    /// its place.
    public init(
        card: Card,
        input: CardInput,
        isSuperseded: Bool = false,
        abilities: CardAbilities,
        copy: SharedCopy.Card,
        image: @escaping CardImage = { _ in nil },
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
        VStack(alignment: .leading, spacing: 14) { inside }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(.quinary, in: .rect(cornerRadius: 12))
    }

    @ViewBuilder private var inside: some View {
        if let headline = plan.headline {
            HeadlineLayout {
                if let image = headline.image {
                    ImageView(url: image.url, alt: image.alt).layoutValue(key: IsCover.self, value: true)
                }
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        Text(card.title).font(.subheadline.weight(.medium)).foregroundStyle(.secondary)
                        Spacer(minLength: 0)
                        standing
                    }
                    Text(headline.title).font(.title2.weight(.semibold))
                    if let note = headline.note { Text(note).foregroundStyle(.secondary) }
                    if let subtitle = card.subtitle { Text(subtitle).font(.callout).foregroundStyle(.secondary) }
                }
                VStack(alignment: .leading, spacing: 12) { BlocksView(blocks: plan.blocks) }
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        } else {
            header
            BlocksView(blocks: plan.blocks, isTop: true)
        }
        if let problem = context.input.problem {
            Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.bad.textColor ?? .red).font(.callout)
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(card.title).font(.title3.weight(.semibold))
                Spacer(minLength: 0)
                standing
                if let count = plan.count { CountView(count: count) }
            }
            if let subtitle = card.subtitle {
                Text(subtitle).font(.callout).foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder private var standing: some View {
        switch context.standing {
        case .live: EmptyView()
        case .done: Label(copy.done, systemImage: "checkmark.circle").cardMeta()
        case .superseded: Label(copy.superseded, systemImage: "clock.arrow.circlepath").cardMeta()
        }
    }
}

/// Never more than a picture: whoever gives it has loaded it from an https address,
/// and has limited how much that may be. See `CardImageLoader`.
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
    let image: CardImage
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
}

extension View {
    /// Short and beside the point: a time, a count, a state.
    func cardMeta() -> some View {
        font(.callout).monospacedDigit().foregroundStyle(.secondary)
    }
}

struct CountView: View {
    let count: CardNode.Count
    @Environment(\.card) private var card

    var body: some View {
        Text(card?.text(of: count) ?? "").cardMeta()
    }
}
