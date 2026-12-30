import SwiftUI
import ViewerCards
import ViewerShared

// The parts of a turn beside its answer. Each takes the width it gets, keeps to the
// column of the text in it, is as high as it needs to be, and never scrolls or
// changes its height in an animation: the conversation has to stay in place.

private extension View {
    /// The column of `MarkdownPartView`.
    func turnColumn(_ alignment: Alignment = .leading) -> some View {
        frame(maxWidth: 720, alignment: alignment)
            .frame(maxWidth: .infinity)
            .fixedSize(horizontal: false, vertical: true)
            .transaction { $0.animation = nil }
    }

    /// The one kind of surface, as behind a card.
    func turnSurface(_ fill: some ShapeStyle = HierarchicalShapeStyle.quinary) -> some View {
        padding(.horizontal, 16)
            .padding(.vertical, 14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(fill, in: .rect(cornerRadius: 12))
    }
}

/// What was asked, on the other side than the answer.
public struct TurnPrompt: View {
    let turn: ViewerTurn
    let copy: SharedCopy

    /// What the bubble is made of where there is no page behind it.
    private let glass: AnyView?
    private let onWidth: (CGFloat) -> Void
    @Environment(\.heightLimit) private var limit

    public init(turn: ViewerTurn, copy: SharedCopy, glass: AnyView? = nil, onWidth: @escaping (CGFloat) -> Void = { _ in }) {
        self.turn = turn
        self.copy = copy
        self.glass = glass
        self.onWidth = onWidth
    }

    public var body: some View {
        Text(turn.prompt)
            .lineSpacing(2)
            .textSelection(.enabled)
            .padding(.horizontal, glass == nil ? 15 : 17)
            .padding(.vertical, glass == nil ? 10 : 12)
            // Else it would be cut to fewer lines, and be as wide as those.
            .fixedSize(horizontal: false, vertical: true)
            .offset(y: -(limit?.from ?? 0))
            .frame(height: limit?.height, alignment: .top)
            // Where it goes on, it has no last line.
            .mask {
                if limit == nil { Rectangle() } else {
                    VStack(spacing: 0) {
                        Rectangle()
                        LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: 30)
                    }
                }
            }
            .background { if let glass { glass } else { RoundedRectangle(cornerRadius: 18).fill(.quinary) } }
            .onGeometryChange(for: CGFloat.self, of: \.size.width) { onWidth($0) }
            .frame(maxWidth: 544, alignment: .trailing)
            .padding(.leading, 60)
            .turnColumn(.trailing)
    }
}

/// What a turn has done so far, in one line that opens into all of it.
public struct TurnSteps: View {
    let notes: [StatusNote]
    /// What the turn does now. `nil` when it is over.
    let label: String?
    let isOpen: Bool
    let toggle: () -> Void
    let copy: SharedCopy

    public init(notes: [StatusNote], label: String?, isOpen: Bool, toggle: @escaping () -> Void, copy: SharedCopy) {
        self.notes = notes
        self.label = label
        self.isOpen = isOpen
        self.toggle = toggle
        self.copy = copy
    }

    public var body: some View {
        if label != nil || !notes.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                if notes.isEmpty {
                    title
                } else {
                    Button(action: toggle) {
                        HStack(spacing: 5) {
                            title
                            Image(systemName: isOpen ? "chevron.down" : "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.tertiary)
                        }
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .help(isOpen ? copy.turn.hideSteps : copy.turn.showSteps)
                }
                if isOpen { list }
            }
            .turnColumn()
        }
    }

    private var title: some View {
        Text(label ?? Self.count(notes.count, copy))
            .font(.callout.weight(.medium))
            .foregroundStyle(label == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(.accentText))
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 5) {
            ForEach(notes.indices, id: \.self) { index in
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(Self.text(of: notes[index])).frame(maxWidth: .infinity, alignment: .leading)
                    Text(Self.time(notes[index].atMs)).monospacedDigit().foregroundStyle(.tertiary)
                }
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .textSelection(.enabled)
        .padding(.leading, 12)
        .overlay(alignment: .leading) { Capsule().fill(.quaternary).frame(width: 2) }
    }

    static func count(_ count: Int, _ copy: SharedCopy) -> String {
        count == 1 ? copy.turn.oneStep : copy.turn.steps.replacingOccurrences(of: "{n}", with: "\(count)")
    }

    static func text(of note: StatusNote) -> String {
        let answer = note.answer?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return answer.isEmpty ? note.text : "\(note.text) → \(answer)"
    }

    static func time(_ ms: Int64) -> String {
        guard ms > 0 else { return "" }
        let parts = Calendar.current.dateComponents(
            [.hour, .minute, .second], from: Date(timeIntervalSince1970: Double(ms) / 1_000)
        )
        return String(format: "%02d:%02d:%02d", parts.hour ?? 0, parts.minute ?? 0, parts.second ?? 0)
    }
}

/// Computer waits for the reader. What is typed is kept only as long as this view is,
/// so its owner keeps it mounted.
public struct TurnQuestion: View {
    let question: PendingQuestion
    /// Returns why the answer did not arrive. The question goes away when it has.
    let answer: (String) async -> String?
    let copy: SharedCopy

    public init(question: PendingQuestion, answer: @escaping (String) async -> String?, copy: SharedCopy) {
        self.question = question
        self.answer = answer
        self.copy = copy
    }

    public var body: some View {
        // Another question is another view, or a late failure of the first one would
        // free the second one while its answer is on its way.
        QuestionView(question: question, answer: answer, copy: copy)
            .id([question.question, question.kind, "\(question.askedAtMs)"] + question.options)
    }

    static func clean(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    static func options(of question: PendingQuestion, _ copy: SharedCopy) -> [String] {
        if !question.options.isEmpty { return question.options }
        return question.kind.lowercased() == "yes_no" ? [copy.turn.yes, copy.turn.no] : []
    }
}

private struct QuestionView: View {
    let question: PendingQuestion
    let answer: (String) async -> String?
    let copy: SharedCopy

    @State private var text = ""
    @State private var isSending = false
    @State private var problem: String?

    var body: some View {
        let options = TurnQuestion.options(of: question, copy)
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(copy.turn.question).font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                Text(question.question).font(.title3.weight(.medium)).textSelection(.enabled)
            }
            if !options.isEmpty {
                Flow(spacing: 8) {
                    ForEach(options.indices, id: \.self) { index in
                        ViewThatFits(in: .horizontal) {
                            Button(options[index]) { send(options[index]) }.quietButton()
                            // The system's button cuts off what does not fit, and this has to be read.
                            Button { send(options[index]) } label: {
                                Text(options[index])
                                    .multilineTextAlignment(.leading)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 4)
                                    .background(.quaternary, in: .rect(cornerRadius: 6))
                                    .contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            HStack(spacing: 8) {
                let hint = options.isEmpty ? copy.turn.answerHint : copy.turn.otherAnswerHint
                TextField(hint, text: $text, prompt: Text(hint))
                    .themeField()
                    .labelsHidden()
                    .onSubmit { send(text) }
                Button(copy.turn.sendAnswer) { send(text) }
                    .buttonStyle(.borderedProminent)
                    .prominentTint()
                    .disabled(TurnQuestion.clean(text).isEmpty)
            }
            if let problem { Text(problem).font(.callout).foregroundStyle(Color.failure.forWords) }
        }
        .disabled(isSending)
        .turnSurface(.tint.opacity(0.16))
        .turnColumn()
    }

    private func send(_ raw: String) {
        let clean = TurnQuestion.clean(raw)
        guard !clean.isEmpty, !isSending else { return }
        isSending = true
        problem = nil
        Task {
            let why = await answer(clean)
            guard let why else { return }
            problem = why
            isSending = false
        }
    }
}

/// Follow-ups that wait until the turn is over.
public struct TurnQueue: View {
    let messages: [InboxMessage]
    let copy: SharedCopy

    public init(messages: [InboxMessage], copy: SharedCopy) {
        self.messages = messages
        self.copy = copy
    }

    public var body: some View {
        if !messages.isEmpty {
            VStack(alignment: .trailing, spacing: 6) {
                Label(copy.turn.queued, systemImage: "clock").labelIconToTitleSpacing(5).font(.callout).foregroundStyle(.secondary)
                ForEach(messages.indices, id: \.self) { index in
                    // As the prompt that it will be, and not there yet.
                    Text(messages[index].text)
                        .lineSpacing(2)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .padding(.horizontal, 15)
                        .padding(.vertical, 10)
                        .overlay { RoundedRectangle(cornerRadius: 16).strokeBorder(.quaternary) }
                        .frame(maxWidth: 544, alignment: .trailing)
                }
            }
            .padding(.leading, 60)
            .turnColumn(.trailing)
        }
    }
}

/// How a turn ended, if not with an answer alone.
public struct TurnBanners: View {
    enum Banner: Equatable {
        case cancelled(String)
        case failed(title: String, text: String)
        case refused(String)
    }

    let turn: ViewerTurn
    let copy: SharedCopy

    public init(turn: ViewerTurn, copy: SharedCopy) {
        self.turn = turn
        self.copy = copy
    }

    public static func isEmpty(_ turn: ViewerTurn) -> Bool { banners(of: turn, .fallback).isEmpty }

    public var body: some View {
        let banners = Self.banners(of: turn, copy)
        if !banners.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                ForEach(banners.indices, id: \.self) { index in
                    switch banners[index] {
                    case .cancelled(let text): Label(text, systemImage: "nosign").labelIconToTitleSpacing(5).font(.callout).foregroundStyle(.secondary)
                    case .failed(let title, let text): notice(title, text).turnSurface(Color.failure.opacity(0.16))
                    case .refused(let text): notice(copy.turn.refused, text).turnSurface()
                    }
                }
            }
            .textSelection(.enabled)
            .turnColumn()
        }
    }

    private func notice(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.headline)
            if !text.isEmpty { Text(text).foregroundStyle(.secondary) }
        }
    }

    /// Cancelling is the reader's own doing, so it is no more than a note.
    static func banners(of turn: ViewerTurn, _ copy: SharedCopy) -> [Banner] {
        var banners: [Banner] = []
        let message = turn.errorMessage?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let status = turn.status.lowercased()
        if status == "cancelled" {
            let reason = message.replacing(/^request cancelled:\s*/.ignoresCase(), with: "")
            // The daemon's usual sentence repeats the word.
            let repeats = reason.isEmpty
                || reason.prefixMatch(of: /(the|this) (request|turn) was cancelled\b/.ignoresCase()) != nil
            banners.append(.cancelled(repeats ? copy.turn.cancelled : "\(copy.turn.cancelled) · \(reason)"))
        } else if !message.isEmpty || status == "failed" {
            // A live error begins with what kind it is. One from the history names it apart.
            let reason = turn.failReason.map { " · " + $0.replacing("_", with: " ") } ?? ""
            if reason.isEmpty, let parts = message.wholeMatch(of: /([^:\n]{1,60}):\s+((?s).+)/) {
                banners.append(.failed(title: String(parts.1), text: String(parts.2)))
            } else {
                banners.append(.failed(title: copy.turn.failed + reason, text: message))
            }
        }
        if !turn.denied.isEmpty { banners.append(.refused(turn.denied.joined(separator: " · "))) }
        return banners
    }
}

/// The quiet line below a turn.
public struct TurnFooter: View {
    let turn: ViewerTurn
    let showsInfo: Bool
    let copyAnswer: () -> Void
    /// The page leaves the answer itself out of the turn, for this not to be drawn again
    /// with every word.
    private var hasWords: Bool { turn.wordCount > 0 || !turn.markdown.isEmpty }
    let openProject: ((String) -> Void)?
    let openSchedule: ((String) -> Void)?
    let copy: SharedCopy
    /// On a sheet, it is told from the answer above by one.
    let hasLine: Bool

    public init(
        turn: ViewerTurn, showsInfo: Bool, copyAnswer: @escaping () -> Void, openProject: ((String) -> Void)?,
        openSchedule: ((String) -> Void)?, copy: SharedCopy, hasLine: Bool = false
    ) {
        self.hasLine = hasLine
        self.turn = turn
        self.showsInfo = showsInfo
        self.copyAnswer = copyAnswer
        self.openProject = openProject
        self.openSchedule = openSchedule
        self.copy = copy
    }

    public var body: some View {
        HStack(spacing: 12) {
            Flow(spacing: 12) {
                if !turn.createdAt.isEmpty { Text(turn.createdAt) }
                if let profile = Self.profile(of: turn) { Text(profile) }
                if let schedule = turn.scheduleName, !schedule.isEmpty {
                    place(schedule, "calendar.badge.clock", openSchedule)
                }
                if let slug = turn.projectSlug, !slug.isEmpty { place(slug, "folder", openProject) }
                if showsInfo {
                    if let duration = Self.duration(turn.durationMs) { Label(duration, systemImage: "stopwatch") }
                    if turn.wordCount > 0 { Label("\(turn.wordCount)", systemImage: "text.word.spacing") }
                    if !turn.toolIcons.isEmpty {
                        Label(turn.toolIcons.joined(separator: " "), systemImage: "wrench.and.screwdriver")
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: copyAnswer) { Label(copy.turn.copyAnswer, systemImage: "document.on.document") }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .help(copy.turn.copyAnswer)
                .opacity(hasWords ? 1 : 0)
                .disabled(!hasWords)
        }
        .labelIconToTitleSpacing(4)
        .font(.callout)
        .monospacedDigit()
        .foregroundStyle(.secondary)
        .padding(.top, hasLine ? 11 : 0)
        .overlay(alignment: .top) { if hasLine { Rectangle().fill(.primary.opacity(0.14)).frame(height: 0.5) } }
        .turnColumn()
    }

    @ViewBuilder private func place(_ name: String, _ symbol: String, _ open: ((String) -> Void)?) -> some View {
        if let open {
            Button { open(name) } label: { Label(name, systemImage: symbol) }
                .buttonStyle(.plain)
                .foregroundStyle(.accentText)
                .pointerStyle(.link)
        } else {
            Label(name, systemImage: symbol)
        }
    }

    static func profile(of turn: ViewerTurn) -> String? {
        let name = turn.profile.isEmpty ? turn.badge : turn.profile
        return name.isEmpty || name.lowercased() == "default" ? nil : name
    }

    static func duration(_ ms: UInt64?) -> String? {
        guard let ms else { return nil }
        return ms < 1_000 ? "\(ms) ms" : String(format: "%.1f s", Double(ms) / 1_000)
    }
}

/// An error that belongs to no turn.
public struct TurnNotice: View {
    let notice: ConversationNotice
    let copy: SharedCopy

    public init(notice: ConversationNotice, copy: SharedCopy) {
        self.notice = notice
        self.copy = copy
    }

    public var body: some View {
        TurnBanners(
            turn: ViewerTurn(
                id: "", status: notice.cancelled ? "cancelled" : "failed", errorMessage: notice.message
            ),
            copy: copy
        )
    }
}

/// Above a conversation that belongs to a project: the way back to it.
struct ConversationProject: View {
    let slug: String
    let open: (String) -> Void

    var body: some View {
        Button { open(slug) } label: { Label(slug, systemImage: "folder") }
            .buttonStyle(.plain)
            .labelIconToTitleSpacing(5)
            .font(.callout)
            .foregroundStyle(.accentText)
            .pointerStyle(.link)
            .turnColumn()
    }
}

struct DocumentHead: View {
    let document: ConversationDocument

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(document.kind == .markdown ? "Markdown" : "Project Hub").font(.subheadline.weight(.semibold)).foregroundStyle(.accentText)
            Text(document.title).font(.pageTitle(document.title))
            if !document.path.isEmpty { Text(document.path).font(.callout.monospaced()).foregroundStyle(.secondary) }
        }
        .textSelection(.enabled)
        .turnColumn()
    }
}

public struct ConversationEmpty: View {
    let title: String
    let subtitle: String
    let copy: SharedCopy

    public init(title: String, subtitle: String, copy: SharedCopy) {
        self.title = title
        self.subtitle = subtitle
        self.copy = copy
    }

    public var body: some View {
        VStack(spacing: 6) {
            let title = title.isEmpty ? copy.brand.app : title
            Text(title).font(.pageTitle(title))
            Text(subtitle.isEmpty ? copy.ask.emptySubtitle : subtitle).font(.title3).foregroundStyle(.secondary)
        }
        .multilineTextAlignment(.center)
        .turnColumn(.center)
    }
}
