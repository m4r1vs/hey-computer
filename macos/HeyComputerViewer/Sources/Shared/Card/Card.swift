import Foundation

/// A card as the tree of elements that the daemon makes of it: `src/widget/tree.rs`.
/// The daemon has its limits for size and depth, and checked what Computer wrote.
/// `Card.init?(view:)` reads one.
public struct Card: Equatable, Sendable {
    public var title: String
    public var subtitle: String?
    /// Of the cards of one group in a conversation only the newest is live.
    public var group: String?
    /// Otherwise it is done: what it was for has happened. Then its inputs are
    /// read-only, and a button works if, and only if, it still has an action.
    public var isActive: Bool
    public var children: [CardNode]
    /// `WidgetSpec.rev`. The names of controls are positions in this one card, so it
    /// goes along with what is drawn, and with each press on it.
    public var rev: String?
    /// The address of the photo that only the daemon has, which is good in this app alone. No tree has
    /// one: whoever shows the card and knows its turn makes it.
    public var stored: String?

    /// Every element below the card, parents before their children.
    public func walk(_ visit: (CardNode) -> Void) {
        func go(_ nodes: [CardNode]) {
            for node in nodes {
                visit(node)
                go(node.children)
            }
        }
        go(children)
    }
}

public indirect enum CardNode: Equatable, Sendable {
    /// A part of the card with a heading of its own.
    case section(title: String?, [CardNode])
    /// Side by side, wrapping when there is no room.
    case row([CardNode])
    /// Cells of equal width.
    case grid([CardNode])
    /// Below each other, usually items. If they are steps, they are numbered.
    case list(numbered: Bool, [CardNode])
    case item(Item)
    /// Folded away until asked for.
    case disclosure(title: String, isOpen: Bool, [CardNode])
    case text(String, role: TextRole, tone: Tone)
    case badge(Badge)
    case code(lang: String?, lines: [[CodeRun]])
    /// What goes, then what comes.
    case diff(lang: String?, lines: [DiffLine])
    case progress(value: Int, max: Int, label: String?)
    case image(url: String, alt: String, aspect: Aspect)
    case divider
    case count(Count)
    case button(Button)
    case toggle(Toggle)
    case slider(Slider)
    case choice(Choice)
    case option(Option)
    case field(Field)
    /// The head of a card. As its first child it takes the place of the card's title.
    case cover(Cover)
    case course(Course)
    /// Two parts, the narrow one first: side by side where there is room.
    case split([CardNode])
    case stepper(Stepper)
    /// Entries of a calendar in the order of the day, with the free time between them.
    case agenda([Entry])
    /// Who is there, in groups by what they have answered.
    case people([PeopleGroup])
    case pages(Pages)
    /// An element this app does not know or could not read. Its children are
    /// shown, and nothing of its own.
    case unknown([CardNode])

    /// One row. With `name` and `checked` it can be ticked, and its action runs
    /// when the tick changes.
    public struct Item: Equatable, Sendable {
        public var title: String
        public var subtitle: String?
        /// Short and set apart: a time, a reference, a count.
        public var meta: String?
        public var icon: Icon?
        public var tone = Tone.neutral
        public var url: String?
        public var name: String?
        public var checked: Bool?
        public var action: CardAction?
        /// Stands in front of the title, and says what `meta` says to older apps.
        public var portion: Portion?
        public var children: [CardNode] = []
    }

    /// How much of an item there is, for each value of the stepper `of`. Without one, the only
    /// entry stands.
    public struct Portion: Equatable, Sendable {
        public var of: String?
        public var amounts: [String]
        /// As many as amounts, or none.
        public var units: [String] = []
    }

    public struct Badge: Equatable, Sendable {
        public var text: String
        public var tone = Tone.neutral
        public var icon: Icon?
    }

    /// How many of the controls that can be ticked and whose name starts with the
    /// segment `of` are ticked.
    public struct Count: Equatable, Sendable {
        public var of: String
        public var label: String
    }

    public struct Button: Equatable, Sendable {
        public var name: String
        public var label: String
        public var tone = Tone.neutral
        public var icon: Icon?
        public var action: CardAction?
    }

    public struct Toggle: Equatable, Sendable {
        public var name: String
        public var label: String
        public var checked: Bool
        public var action: CardAction?
    }

    public struct Slider: Equatable, Sendable {
        public var name: String
        public var label: String
        public var min: Int
        public var max: Int
        public var step: Int
        public var value: Int
        public var unit: String?
        public var action: CardAction?
    }

    public struct Choice: Equatable, Sendable {
        public var name: String
        public var label: String
        /// That of the chosen option.
        public var value: String?
        public var action: CardAction?
        public var options: [Option]
    }

    public struct Option: Equatable, Sendable {
        public var value: String
        public var label: String
    }

    /// A line of text to type. Its action runs when the line is sent.
    public struct Field: Equatable, Sendable {
        public var name: String
        public var label: String
        public var value: String?
        public var action: CardAction?
    }

    /// A picture, and what stands on it or below it. Everything can be missing.
    public struct Cover: Hashable, Sendable {
        /// Shown without a `url`, or if that picture does not load.
        public var scene: CardScene?
        public var url: String?
        /// The photo is with a note, and only the daemon has it: see `Card.stored`.
        public var isStored = false
        /// What is on the photo.
        public var alt = ""
        /// Small and first: where, or what sort of thing.
        public var over: String?
        /// When.
        public var overNote: String?
        /// The one large number, with its sign.
        public var figure: String?
        public var title: String?
        public var note: String?
        /// Below the picture.
        public var figures: [Figure] = []
        /// Drawn in the place of a picture, below the words.
        public var track: Track?
        /// Time from left to right, and what is planned in it.
        public var hours: Hours?
    }

    /// How far something has come: a line through its stops. If it goes `into` another line, it
    /// leaves that one at its beginning and comes back to it at its end.
    public struct Track: Hashable, Sendable {
        public var into: String?
        public var state: EndState
        /// Not meant to arrive yet.
        public var isDraft = false
        public var stops: [Stop]
    }

    public struct Stop: Hashable, Sendable {
        public var label: String
        public var value: String?
        public var state: StopState
    }

    public enum EndState: String, CaseIterable, Sendable {
        /// Nothing is in the way any more.
        case now
        /// It has arrived.
        case done
        /// It never will.
        case bad
        case open
    }

    public enum StopState: String, CaseIterable, Sendable {
        /// Nothing to pass, only a place on the way.
        case plain
        case done
        /// Passed, and something about it is worth a look.
        case warn
        case now, bad, open
    }

    /// Minutes count from the midnight that the first row begins with.
    public struct Hours: Hashable, Sendable {
        public var from: Int
        public var to: Int
        /// When the data was read, and how that is written.
        public var now: Int?
        public var nowText: String?
        public var ticks: [Tick] = []
        /// One for a day, seven for a week.
        public var rows: [Row] = []
        /// Entries that take whole rows.
        public var panes: [Pane] = []

        public struct Tick: Hashable, Sendable {
            public var at: Int
            public var text: String
        }

        public struct Row: Hashable, Sendable {
            public var label: String?
            public var note: String?
            public var isToday = false
            public var spans: [Span] = []
            /// Beside the entries: a birthday takes no time.
            public var aside: String?
        }

        public struct Span: Hashable, Sendable {
            public var from: Int
            public var to: Int
            /// Those at one time stand above each other.
            public var lane = 0
            public var lanes = 1
            public var look = Look.solid
            /// Shown where there is room.
            public var title: String?
            /// Nobody knows when it ends.
            public var isOpen = false
            /// Over already, or not what the card is about.
            public var isFaint = false
        }

        public struct Pane: Hashable, Sendable {
            public var first: Int
            public var last: Int
            public var title: String
            public var look = Look.clear
            public var begins = true
            public var ends = true
        }
    }

    /// Whose time it is, without a color: work is solid, private is clear.
    public enum Look: String, CaseIterable, Sendable {
        case solid, clear, way, free
    }

    public struct Entry: Equatable, Sendable {
        public var when: String?
        public var whenNote: String?
        public var look = Look.solid
        /// 1 if it begins while the one above is not over.
        public var lane = 0
        public var isFaint = false
        /// It is a way itself: a flight, a night on a train.
        public var isJourney = false
        public var title: String
        public var subtitle: String?
        /// The way there, another time zone, what it is in the way of.
        public var notes: [Badge] = []
        public var url: String?
        public var button: Button?
    }

    /// One for each row of the cover's `hours`, and one of them is shown.
    public struct Pages: Equatable, Sendable {
        /// The one that is shown first.
        public var current: Int
        public var pages: [[CardNode]]
    }

    public struct PeopleGroup: Equatable, Sendable {
        public var label: String
        public var answer: Answer
        public var people: [Person]
        public var more: String?
    }

    public struct Person: Equatable, Sendable {
        public var name: String
        public var initials: String
        public var note: String?
    }

    public enum Answer: String, CaseIterable, Sendable { case yes, maybe, open, no }

    public struct Figure: Hashable, Sendable {
        public var label: String
        public var value: String
        public var unit: String?
    }

    /// Values over time. If any point has a `low`, the temperatures are ranges, else a line.
    public struct Course: Equatable, Sendable {
        /// What a point stands for. An older daemon does not say it.
        public var per: Per?
        public var amountLabel: String?
        public var extraLabel: String?
        /// The point that the card's cover is about. It has none of its own.
        public var current: Int?
        public var points: [Point]
    }

    public enum Per: String, CaseIterable, Sendable { case day, hour }

    /// What is missing is not known, which is not 0.
    public struct Point: Equatable, Sendable {
        public var label: String
        public var sky: Sky?
        /// Degrees.
        public var low: Int?
        public var high: Int?
        /// In thousandths of a full bar.
        public var amount: Int?
        public var amountText: String?
        public var extra: String?
        /// Of `extra`.
        public var tone = Tone.neutral
        /// Takes the place of the card's cover while this point is chosen.
        public var cover: Cover?
    }

    /// A whole number that goes up and down by one.
    public struct Stepper: Equatable, Sendable {
        public var name: String
        public var label: String
        public var value: Int
        public var min: Int
        public var max: Int
        /// What it shows, for each value from `min` on.
        public var texts: [String]
    }

    /// Without the fallback that a cover, a course and others bring for older apps: that is no
    /// part of the card. Of pages all, as each of them can be shown.
    public var children: [CardNode] {
        switch self {
        case .section(_, let children), .row(let children), .grid(let children), .list(_, let children), .split(let children),
             .disclosure(_, _, let children), .unknown(let children):
            children
        case .pages(let pages): pages.pages.flatMap(\.self)
        case .agenda(let entries): entries.compactMap(\.button).map(CardNode.button)
        case .item(let item): item.children
        case .choice(let choice): choice.options.map(CardNode.option)
        case .text, .badge, .code, .diff, .progress, .image, .divider, .count, .button, .toggle, .slider,
             .option, .field, .cover, .course, .stepper, .people:
            []
        }
    }

    /// Of a control, also of an item that can be ticked. A card has each only once.
    public var name: String? {
        switch self {
        case .item(let item): item.name
        case .button(let button): button.name
        case .toggle(let toggle): toggle.name
        case .slider(let slider): slider.name
        case .stepper(let stepper): stepper.name
        case .choice(let choice): choice.name
        case .field(let field): field.name
        default: nil
        }
    }

    public var action: CardAction? {
        switch self {
        case .item(let item): item.action
        case .button(let button): button.action
        case .toggle(let toggle): toggle.action
        case .slider(let slider): slider.action
        case .choice(let choice): choice.action
        case .field(let field): field.action
        default: nil
        }
    }
}

/// What a control does. The text is what the person sees happen.
public enum CardAction: Equatable, Sendable {
    /// Asks Computer this.
    case prompt(String)
    /// Puts the text into the composer and sends nothing. `hint` is only the
    /// composer's placeholder.
    case compose(String, hint: String?)
    /// Opens the page.
    case url(String)
    /// Asks Computer this, together with what the inputs of the card hold.
    case submit(String)
    /// Something the daemon does itself. What it is, only the daemon knows.
    /// `sends`: it starts a turn, as a message would.
    case host(id: String, sends: Bool)
    /// An action this app does not know. The control cannot be used.
    case unknown

    /// Whether it starts a turn.
    public var sends: Bool {
        switch self {
        case .prompt, .submit: true
        case .host(_, let sends): sends
        case .compose, .url, .unknown: false
        }
    }
}

/// What something means, never a color.
public enum Tone: String, CaseIterable, Sendable {
    case neutral, accent, good, warn, bad
}

public enum TextRole: String, CaseIterable, Sendable {
    case body
    /// The one sentence the card is about.
    case lead
    /// Beside the point: a remark, a reason, what was left out.
    case note
    /// Somebody else's words.
    case quote
}

public enum Aspect: String, CaseIterable, Sendable {
    case square, wide, tall
}

public enum Icon: String, CaseIterable, Sendable {
    case calendar, clock, place, person, chat, mail, video, train, bus, task, check, warning, error, info
    case light, music, play, link, code, branch, memory, note
    case way, bike, car, plane, again, globe
}

/// The pictures of `assets/scenes`, by the names of their files.
public enum CardScene: String, CaseIterable, Sendable {
    case sun, partly, fog, rain, storm, snow, dusk, night
    case drizzle, gale, fogNight = "fog_night", snowSun = "snow_sun", snowNight = "snow_night"
    case cloud, cloudNight = "cloud_night", rainNight = "rain_night"
}

/// The small drawing of a point.
public enum Sky: String, CaseIterable, Sendable {
    case sun, partly, cloud, fog, drizzle, rain, downpour, sleet, snow, thunder, wind
    case night, partlyNight = "partly_night"
}

/// Neighbouring characters of one line that are colored alike.
public struct CodeRun: Equatable, Sendable {
    public var token: CodeToken
    public var text: String
}

/// The names of `markdown_reformed::highlight::Token`. How each looks: `CodeColors`.
public enum CodeToken: String, CaseIterable, Sendable {
    case fg, comment, kw, decl, num, op, type, prim, str, fn, const, meta, module, del, title, strong, em
}

public struct DiffLine: Equatable, Sendable {
    public enum Op: String, CaseIterable, Sendable {
        case same, del, add
    }

    public var op: Op
    public var runs: [CodeRun]

    public init(op: Op, runs: [CodeRun]) {
        self.op = op
        self.runs = runs
    }
}
