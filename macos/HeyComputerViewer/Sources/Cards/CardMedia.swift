import AppKit
import SwiftUI
import ViewerShared

struct ImageView: View {
    let url: String
    let alt: String
    var aspect = Aspect.square
    @Environment(\.card) private var card
    @State private var image: NSImage?

    private var ratio: CGFloat {
        switch aspect {
        case .square: 1
        case .wide: 16 / 9
        case .tall: 2 / 3
        }
    }

    var body: some View {
        // As high with a picture as without, so that nothing moves when it is there.
        Rectangle().fill(.quaternary)
            .overlay {
                if let image {
                    Image(nsImage: image).resizable().scaledToFill()
                } else {
                    Image(systemName: "photo").imageScale(.large).foregroundStyle(.tertiary)
                }
            }
            .aspectRatio(ratio, contentMode: .fit)
            .clipShape(.rect(cornerRadius: 8))
            .accessibilityElement()
            .accessibilityLabel(alt)
            .help(alt)
            .task(id: url) {
                image = nil
                guard let link = CardLink(url) else { return }
                let loaded = await card?.image(link.url)
                // By now it can be the picture of another card.
                if !Task.isCancelled { image = loaded }
            }
    }
}

/// Code, or a change to it. Lines wrap: a scroller in here would take the wheel from
/// the conversation.
struct CodeView: View {
    let lines: [DiffLine]
    let isDiff: Bool
    @Environment(\.colorScheme) private var scheme

    /// A view for each line takes 0.7 ms, which 2,000 lines of memory cannot have. From
    /// here on, neighbors share one, and what wraps begins below the sign.
    static let maxSingle = 60
    /// Of the lines that share one view: a layer has a limit too.
    private static let maxShared = 40

    /// Neighbors of one kind.
    static func shared(_ lines: [DiffLine]) -> [Range<Int>] {
        lines.indices.reduce(into: []) { parts, index in
            if let last = parts.last, last.count < maxShared, lines[last.lowerBound].op == lines[index].op {
                parts[parts.count - 1] = last.lowerBound..<index + 1
            } else {
                parts.append(index..<index + 1)
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if lines.count > Self.maxSingle {
                let parts = Self.shared(lines)
                ForEach(parts.indices, id: \.self) { index in
                    Text(text(parts[index]))
                        .lineSpacing(2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 1)
                        .background(background(lines[parts[index].lowerBound].op))
                }
            } else {
                ForEach(lines.indices, id: \.self) { index in
                    let line = lines[index]
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        if isDiff {
                            Text(line.op.sign).foregroundStyle(line.op.color ?? .secondary).frame(width: 10)
                        }
                        Text(text(line.runs)).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 1)
                    .background(background(line.op))
                }
            }
        }
        .font(.callout.monospaced())
        .textSelection(.enabled)
        .padding(.vertical, 8)
        .background(.quinary)
        .clipShape(.rect(cornerRadius: 8))
    }

    private func background(_ op: DiffLine.Op) -> Color { op.color?.opacity(0.12) ?? .clear }

    private func text(_ part: Range<Int>) -> AttributedString {
        part.reduce(into: AttributedString()) { all, index in
            if index > part.lowerBound { all += AttributedString("\n") }
            if isDiff {
                var sign = AttributedString(lines[index].op.sign + " ")
                sign.foregroundColor = lines[index].op.color ?? .secondary
                all += sign
            }
            all += text(lines[index].runs)
        }
    }

    private func text(_ runs: [CodeRun]) -> AttributedString {
        // An empty line is as high as the others.
        guard runs.contains(where: { !$0.text.isEmpty }) else { return AttributedString(" ") }
        return runs.reduce(into: AttributedString()) { line, run in
            var part = AttributedString(run.text)
            if let color = run.token.color(isDark: scheme == .dark) { part.foregroundColor = color }
            line += part
        }
    }
}

private extension DiffLine.Op {
    var sign: String {
        switch self {
        case .same: " "
        case .del: "−"
        case .add: "+"
        }
    }

    var color: Color? {
        switch self {
        case .same: nil
        case .del: .red
        case .add: .green
        }
    }
}

private extension CodeToken {
    /// Those of `--tk-*` in `viewer.css`, so that code looks as it does in the answer
    /// around the card.
    func color(isDark: Bool) -> Color? {
        let hex: (light: Int, dark: Int)
        switch self {
        case .fg: return nil
        case .comment: hex = (0x6F6E69, 0x878580)
        case .doc: hex = (0xB7B5AC, 0x575653)
        case .kw: hex = (0x66800B, 0x879A39)
        case .op: hex = (0xAF3029, 0xD14D41)
        case .str: hex = (0x24837B, 0x3AA99F)
        case .fn, .entity: hex = (0xBC5215, 0xDA702C)
        case .type: hex = (0xAD8301, 0xD0A215)
        case .prop: hex = (0x205EA6, 0x4385BE)
        case .num: hex = (0x5E409D, 0x8B7EC8)
        case .meta: hex = (0xA02F6F, 0xCE5D97)
        }
        let value = isDark ? hex.dark : hex.light
        return Color(
            red: Double(value >> 16 & 0xFF) / 255, green: Double(value >> 8 & 0xFF) / 255, blue: Double(value & 0xFF) / 255
        )
    }
}
