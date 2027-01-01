import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerShared

/// The lines of a `ConversationPicker`, for the switcher and for the page of all conversations.
struct ConversationRows: View {
    let appState: AppState
    let picker: ConversationPicker
    /// On the page, which has room for the days.
    var hasHeadings = false

    var body: some View {
        let sections = picker.sections
        let isCounting = sections.first?.rows.first.map { if case .active = $0 { true } else { false } } ?? false
        // It counts while something runs.
        TimelineView(.periodic(from: .now, by: isCounting ? 1 : 30)) { lines(sections, at: $0.date) }
    }

    private func lines(_ sections: [ConversationSection], at now: Date) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(sections) { section in
                if hasHeadings, let title = section.title {
                    Text(title)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(.quiet)
                        .padding(.horizontal, 20)
                        .frame(height: 40, alignment: .bottom)
                        .padding(.bottom, 4)
                        .accessibilityAddTraits(.isHeader)
                }
                ForEach(section.rows) { row in
                    line(row, at: now)
                        .id(row.id)
                        .background { RowEnd() }
                }
            }
            if sections.isEmpty { nothing.background { RowEnd() } }
        }
        .coordinateSpace(.named(RowEnd.space))
    }

    @ViewBuilder private func line(_ row: ConversationRow, at now: Date) -> some View {
        let isSelected = picker.selection == row.id
        let mark: RowMark = !isSelected ? .none : !hasHeadings ? .filled : picker.mover == .pointer ? .pointed : .outlined
        if let question = row.question {
            QuestionCard(
                question: question, heading: .init(title: row.title, time: time(of: row, at: now)),
                choices: question.choices(appState.copy), chosen: isSelected ? picker.choice : nil,
                problem: picker.problems[row.id], copy: appState.copy, isInGlass: !hasHeadings
            ) { picker.answer($0, of: row) }
                .overlay { if mark == .filled || mark == .outlined { RoundedRectangle(cornerRadius: 26).strokeBorder(.accentText, lineWidth: 2) } }
                .contentShape(.rect(cornerRadius: 26))
                .onTapGesture { picker.open(row) }
                .onHover { picker.point(at: row.id, $0) }
                .padding(.bottom, 4)
        } else {
            Button { picker.open(row) } label: {
                ConversationLine(row: row, time: time(of: row, at: now), copy: appState.copy, mark: mark)
            }
            .buttonStyle(.plain)
            .onHover { picker.point(at: row.id, $0) }
        }
    }

    private func time(of row: ConversationRow, at now: Date) -> Text {
        Text(row.time(appState.copy, since: now.timeIntervalSince(appState.historyTime), now: now))
    }

    @ViewBuilder private var nothing: some View {
        let list = appState.copy.list
        VStack(spacing: 4) {
            if !appState.isBooted {
                Text(list.loading).foregroundStyle(.quiet)
            } else if picker.words.isEmpty {
                Text(appState.copy.empty.conversations).font(.system(size: 17, weight: .semibold))
            } else if picker.isSearching {
                Text(list.searching).foregroundStyle(.quiet)
            } else {
                Text(list.noMatches).font(.system(size: 17, weight: .semibold))
                Text(list.noMatchesHint).foregroundStyle(.quiet)
            }
        }
        .font(.system(size: 14))
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .padding(.top, 36)
        .padding(.bottom, 40)
    }
}

/// How the chosen row stands out. The switcher is all about choosing. On the page that would be louder than what
/// is on it, a question above all.
private enum RowMark { case none, filled, outlined, pointed }

/// Where the rows end, from the top of the list.
struct RowEnds: PreferenceKey {
    static let defaultValue: [CGFloat] = []
    static func reduce(value: inout [CGFloat], nextValue: () -> [CGFloat]) { value += nextValue() }
}

private struct RowEnd: View {
    static let space = "conversation rows"

    var body: some View {
        GeometryReader { Color.clear.preference(key: RowEnds.self, value: [$0.frame(in: .named(Self.space)).maxY]) }
    }
}

/// One conversation: what it is about, what it does or said, and since when.
private struct ConversationLine: View {
    static let height: CGFloat = 64

    let row: ConversationRow
    let time: Text
    let copy: SharedCopy
    let mark: RowMark

    var body: some View {
        HStack(spacing: 10) {
            switch row.state {
            case .running: RunningMark().foregroundStyle(ink(.accentText))
            case .queued: Circle().frame(width: 8, height: 8).frame(width: 22).foregroundStyle(ink(.quiet)).accessibilityHidden(true)
            default: EmptyView()
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title).font(.system(size: 15, weight: row.isUnseen ? .bold : .medium)).lineLimit(1)
                let detail = row.detail(copy)
                if !detail.isEmpty {
                    HStack(spacing: 5) {
                        if row.state == .failed { Text("!").fontWeight(.heavy).accessibilityHidden(true) }
                        Text(detail).lineLimit(1)
                    }
                    .font(.system(size: 13))
                    .foregroundStyle(row.state == .failed ? ink(Color.failure.forWords) : ink(.quiet))
                }
            }
            Spacer(minLength: 10)
            time.font(.system(size: 13, weight: .medium)).monospacedDigit().foregroundStyle(ink(.quiet)).fixedSize()
            if row.isUnseen {
                Circle().frame(width: 9, height: 9).foregroundStyle(ink(.accentText)).accessibilityLabel(copy.list.unseen)
            }
        }
        .foregroundStyle(ink(.primary))
        .padding(.horizontal, 20)
        .frame(height: Self.height)
        .background {
            switch mark {
            case .none: EmptyView()
            case .filled: SelectedFill()
            case .outlined: Capsule().fill(.primary.opacity(0.06)).overlay { Capsule().strokeBorder(.accentText, lineWidth: 2) }
            case .pointed: Capsule().fill(.primary.opacity(0.06))
            }
        }
        .contentShape(.capsule)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(mark == .none ? [] : .isSelected)
    }

    /// On the fill everything is white.
    private func ink(_ style: some ShapeStyle) -> AnyShapeStyle {
        mark == .filled ? AnyShapeStyle(.white) : AnyShapeStyle(style)
    }
}

private struct SelectedFill: View {
    var body: some View {
        Capsule().fill(.tint)
            .prominentTint()
            .overlay { Capsule().fill(LinearGradient(colors: [.white.opacity(0.09), .clear], startPoint: .top, endPoint: .center)) }
            .overlay { Capsule().strokeBorder(.white.opacity(0.22), lineWidth: 0.5) }
    }
}

/// Turns while Computer works.
private struct RunningMark: View {
    @Environment(\.accessibilityReduceMotion) private var isStill
    @State private var isTurned = false

    var body: some View {
        Cookie(lobes: 7)
            .frame(width: 22, height: 22)
            .rotationEffect(.degrees(isTurned ? 360 : 0))
            .animation(isStill ? nil : .linear(duration: 8).repeatForever(autoreverses: false), value: isTurned)
            .onAppear { isTurned = !isStill }
            .accessibilityHidden(true)
    }
}

/// The field at the top of a list. What the keys do to the list is for `ConversationPicker.press`.
struct ConversationSearchField: View {
    let appState: AppState
    @Bindable var picker: ConversationPicker
    var size: CGFloat = 20

    @FocusState private var isFocused: Bool

    var body: some View {
        HStack(spacing: size * 0.7) {
            Image(systemName: "magnifyingglass").font(.system(size: size * 0.9, weight: .medium)).accessibilityHidden(true)
            TextField(
                appState.copy.list.search, text: $picker.query,
                prompt: Text(appState.copy.list.search).foregroundStyle(.quiet)
            )
            .textFieldStyle(.plain)
            .font(.system(size: size, weight: size > 16 ? .medium : .regular))
            .focused($isFocused)
            if !picker.query.isEmpty {
                Button { picker.query = "" } label: { Image(systemName: "xmark.circle.fill").font(.system(size: size * 0.8)) }
                    .buttonStyle(.plain)
                    .foregroundStyle(.quiet)
                    .help(appState.copy.list.clearSearch)
                    .accessibilityLabel(appState.copy.list.clearSearch)
            }
        }
        .onChange(of: picker.focusTrigger) { isFocused = true }
    }
}
