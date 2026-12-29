import AppKit
import SwiftUI
import ViewerShared

/// Entries below each other. The marks at their side are what stands on the axis above, turned
/// upright: solid or clear, side by side where two are at one time, and not there where it is free.
struct AgendaView: View {
    let entries: [CardNode.Entry]
    @Environment(\.card) private var card
    @Environment(\.self) private var environment
    @Environment(\.colorSchemeContrast) private var contrast

    private var hasLanes: Bool { entries.contains { $0.lane > 0 } }

    /// So that all marks stand in one line.
    private var timeWidth: CGFloat {
        let size = NSFont.preferredFont(forTextStyle: .body).pointSize, small = NSFont.preferredFont(forTextStyle: .callout).pointSize
        func width(_ text: String?, _ font: NSFont) -> CGFloat { ((text ?? "") as NSString).size(withAttributes: [.font: font]).width }
        return entries.map {
            max(width($0.when, .monospacedDigitSystemFont(ofSize: size, weight: .semibold)), width($0.whenNote, .monospacedDigitSystemFont(ofSize: small, weight: .regular)))
        }.max().map { $0.rounded(.up) + 1 } ?? 0
    }

    var body: some View {
        let timeWidth = timeWidth, laneWidth: CGFloat = hasLanes ? 13 : 5
        VStack(alignment: .leading, spacing: 0) {
            ForEach(entries.indices, id: \.self) { index in
                let entry = entries[index]
                if entry.look == .free {
                    Text(entry.title).font(.callout).foregroundStyle(.smallPrint)
                        .padding(.leading, timeWidth + 28 + laneWidth).padding(.vertical, 12)
                } else {
                    row(entry, timeWidth, laneWidth)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// What is over has quiet words, all in the one color that can still be read.
    private func words(_ entry: CardNode.Entry) -> AnyShapeStyle {
        entry.look == .way || entry.isFaint && contrast != .increased ? AnyShapeStyle(.smallPrint) : AnyShapeStyle(.primary)
    }

    private func row(_ entry: CardNode.Entry, _ timeWidth: CGFloat, _ laneWidth: CGFloat) -> some View {
        let accent = AccentText.color(in: environment)
        return HStack(alignment: .top, spacing: 14) {
            VStack(alignment: .trailing, spacing: 2) {
                if let when = entry.when { Text(when).fontWeight(.semibold).foregroundStyle(words(entry)) }
                if let note = entry.whenNote { Text(note).font(.callout).foregroundStyle(.smallPrint) }
            }
            .monospacedDigit().lineLimit(1)
            .frame(width: timeWidth, alignment: .trailing)
            .padding(.vertical, 7)
            // It has a place of its own, so that the words of two at one time begin in one line.
            Color.clear.frame(width: laneWidth)
                .overlay(alignment: .leading) { mark(entry, accent).opacity(entry.isFaint && contrast != .increased ? 0.4 : 1).frame(width: 5).padding(.leading, entry.lane > 0 ? 8 : 0).padding(.top, 3).padding(.bottom, entry.look == .way ? -3 : 3) }
            TitleAndMeta {
                VStack(alignment: .leading, spacing: 2) {
                    title(entry)
                    if let subtitle = entry.subtitle { Text(subtitle).font(.callout).foregroundStyle(.smallPrint) }
                    if !entry.notes.isEmpty { notes(entry).padding(.top, 1) }
                }
                if let button = entry.button { join(button) }
            }
            .padding(.vertical, 7)
        }
        .fixedSize(horizontal: false, vertical: true)
        // One thing to say, with the link and the call as what can be done with it.
        .accessibilityElement(children: .combine)
    }

    /// Only its symbol: the word would stand in each row of a day full of calls.
    private func join(_ button: CardNode.Button) -> some View {
        Button { card?.run(.button(button)) } label: {
            Image(systemName: button.icon?.symbol ?? "arrow.up.forward").foregroundStyle(.accentText)
                .frame(width: 28, height: 20).contentShape(.rect)
        }
        .buttonStyle(.plain).pointerStyle(.link).help(button.label).accessibilityLabel(button.label)
        .disabled(card?.canRun(.button(button)) != true)
    }

    private func notes(_ entry: CardNode.Entry) -> some View {
        Flow(spacing: 14, lineSpacing: 3) {
            ForEach(entry.notes.indices, id: \.self) { index in
                let note = entry.notes[index]
                let symbol = note.icon?.symbol ?? note.tone.symbol
                let color: Color? = note.tone.textColor
                Text("\(symbol.map { Text("\(Image(systemName: $0)) ") } ?? Text(verbatim: ""))\(Text(note.text))")
                    .foregroundStyle(color.map(AnyShapeStyle.init) ?? (note.tone == .warn ? AnyShapeStyle(.primary) : AnyShapeStyle(.smallPrint)))
            }
        }
        .font(.callout)
    }

    @ViewBuilder private func mark(_ entry: CardNode.Entry, _ accent: Color) -> some View {
        switch entry.look {
        // From one place to another, and not only up to what follows.
        case .solid where entry.isJourney, .clear where entry.isJourney:
            VStack(spacing: 0) {
                Circle().frame(width: 6, height: 6)
                Rectangle().frame(width: 2)
                Circle().frame(width: 6, height: 6)
            }
            .foregroundStyle(accent).padding(.vertical, 6)
        case .solid: Capsule().fill(accent)
        case .clear: Capsule().strokeBorder(accent, lineWidth: 1.5)
        case .way:
            VStack(spacing: 0) {
                Circle().frame(width: 6, height: 6)
                Rectangle().frame(width: 2)
            }
            .foregroundStyle(accent).padding(.top, 9)
        case .free: Color.clear
        }
    }

    @ViewBuilder private func title(_ entry: CardNode.Entry) -> some View {
        let words = Text(entry.title).fontWeight(entry.look == .way ? .regular : .medium)
            .foregroundStyle(self.words(entry))
        if let url = entry.url, card?.access(.url(url)) == .ready {
            Button { card?.open(url) } label: { words.multilineTextAlignment(.leading) }.buttonStyle(.plain).pointerStyle(.link)
        } else {
            words
        }
    }
}

/// Who comes: those who said so are there, those who did not answer are only a line, as an entry
/// that is not sure would be.
struct PeopleView: View {
    let groups: [CardNode.PeopleGroup]
    @Environment(\.cardAccent) private var accentColor
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        // Two small groups share a line.
        Flow(spacing: 40, lineSpacing: 20) {
            ForEach(groups.indices, id: \.self) { index in
                let group = groups[index]
                VStack(alignment: .leading, spacing: 9) {
                    Text(group.label).font(.callout).foregroundStyle(.smallPrint)
                    Flow(spacing: 18, lineSpacing: 9) {
                        ForEach(group.people.indices, id: \.self) { person(group.people[$0], group.answer) }
                        if let more = group.more { Text(more).foregroundStyle(.smallPrint).frame(height: 30) }
                    }
                }
            }
        }
    }

    private func person(_ person: CardNode.Person, _ answer: CardNode.Answer) -> some View {
        let accent = AccentText.mark(of: accentColor, isDark: scheme == .dark)
        let isThere = answer == .yes
        return HStack(spacing: 8) {
            Text(person.initials).accessibilityHidden(true).font(.caption.weight(.semibold))
                .foregroundStyle(isThere ? AnyShapeStyle(scheme == .dark ? .black.opacity(0.85) : .white) : AnyShapeStyle(.primary))
                .frame(width: 30, height: 30)
                .background {
                    if isThere { Circle().fill(accent) } else {
                        Circle().strokeBorder(accent, style: StrokeStyle(lineWidth: 1.5, dash: answer == .no ? [] : [3, 2.6]))
                    }
                }
            VStack(alignment: .leading, spacing: 0) {
                Text(person.name)
                if let note = person.note { Text(note).font(.caption).foregroundStyle(.smallPrint) }
            }
        }
        .opacity(answer == .no ? 0.6 : 1)
        .accessibilityElement(children: .combine)
    }
}

/// The card's own, or that of the row that is chosen above.
struct PagesView: View {
    let pages: [[CardBlock]]
    @Environment(\.card) private var card

    var body: some View {
        let index = card.flatMap { $0.input.page(of: $0.card) } ?? 0
        if pages.indices.contains(index) { BlocksView(blocks: pages[index]).id(index) }
    }
}
