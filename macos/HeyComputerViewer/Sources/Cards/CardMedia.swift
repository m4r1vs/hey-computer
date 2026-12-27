import AppKit
import SwiftUI
import ViewerShared

struct ImageView: View {
    private let url: String
    private let alt: String
    private let aspect: Aspect
    private let size: PictureSize
    @Environment(\.card) private var card
    @State private var image: NSImage?

    init(url: String, alt: String, aspect: Aspect = .square, isCover: Bool = false) {
        self.url = url
        self.alt = alt
        self.aspect = aspect
        size = isCover ? .cover : aspect.size
        _image = State(initialValue: CardScope.known(url, size))
    }

    var body: some View {
        PictureButton(url: url, alt: alt, image: image) {
            // As high with a picture as without, so that nothing moves when it is there.
            Rectangle().fill(.quaternary)
                .overlay {
                    if let image {
                        Image(nsImage: image).resizable().scaledToFill()
                    } else {
                        Image(systemName: "photo").imageScale(.large).foregroundStyle(.tertiary)
                    }
                }
                .aspectRatio(aspect.ratio, contentMode: .fit)
                .clipShape(.rect(cornerRadius: CardMetrics.innerRadius))
        }
        .frame(maxWidth: aspect.maxWidth)
        .task(id: url) {
            image = CardScope.known(url, size)
            let loaded = await card?.picture(url, size)
            // By now it can be the picture of another card.
            if !Task.isCancelled { image = loaded }
        }
    }
}

private extension Aspect {
    var ratio: CGFloat {
        switch self {
        case .square: 1
        case .wide: 16 / 9
        case .tall: 2 / 3
        }
    }

    var maxWidth: CGFloat {
        switch self {
        case .square: 260
        case .wide: .infinity
        case .tall: 200
        }
    }

    var size: PictureSize {
        switch self {
        case .square: PictureSize(width: 520, height: 520)
        case .wide: PictureSize(width: 1_456, height: 819)
        case .tall: PictureSize(width: 400, height: 600)
        }
    }
}

/// Code, or a change to it. Lines wrap: a scroller in here would take the wheel from
/// the conversation.
struct CodeView: View {
    let lines: [DiffLine]
    let isDiff: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast
    private let shape = RoundedRectangle(cornerRadius: CardMetrics.innerRadius)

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
                        .padding(edges(parts[index]))
                        .background(background(lines[parts[index].lowerBound].op))
                }
            } else {
                ForEach(lines.indices, id: \.self) { index in
                    let line = lines[index]
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        if isDiff {
                            Text(line.op.sign).foregroundStyle(line.op.signColor).frame(width: 10)
                        }
                        Text(text(line.runs)).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(edges(index..<index + 1))
                    .background(background(line.op))
                }
            }
        }
        .font(.callout.monospaced())
        .textSelection(.enabled)
        // The one thing with a ground of its own: its colors are made for a page, and not for any color.
        .background(scheme == .dark ? Color(white: 0.07).opacity(0.82) : .white.opacity(0.85))
        .clipShape(shape)
        .overlay {
            if contrast == .increased { shape.strokeBorder(.primary.opacity(0.5), lineWidth: 0.5).allowsHitTesting(false) }
        }
    }

    /// The color of the first and the last line goes on to the edge.
    private func edges(_ part: Range<Int>) -> EdgeInsets {
        EdgeInsets(
            top: part.lowerBound == 0 ? 11 : 1, leading: 12, bottom: part.upperBound == lines.count ? 11 : 1, trailing: 12
        )
    }

    private func background(_ op: DiffLine.Op) -> Color { op.color?.opacity(0.1) ?? .clear }

    private func text(_ part: Range<Int>) -> AttributedString {
        part.reduce(into: AttributedString()) { all, index in
            if index > part.lowerBound { all += AttributedString("\n") }
            if isDiff {
                var sign = AttributedString(lines[index].op.sign + " ")
                sign.foregroundColor = lines[index].op.signColor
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

    var signColor: Color { color?.mix(with: .primary, by: 0.42) ?? .secondary }
}

private extension CodeToken {
    /// Those of `--tk-*` in `viewer.css`, so that code looks as it does in the answer
    /// around the card. Where one had less than 4.5 to 1 on the red or the green of a
    /// diff, it is moved toward black or white until it has.
    func color(isDark: Bool) -> Color? {
        let hex: (light: Int, dark: Int)
        switch self {
        case .fg: return nil
        case .comment: hex = (0x6C6B66, 0x8F8E89)
        case .doc: hex = (0x6C6B65, 0x8E8E8C)
        case .kw: hex = (0x5C730A, 0x879A39)
        case .op: hex = (0xAF3029, 0xD96D63)
        case .str: hex = (0x217770, 0x3AA99F)
        case .fn, .entity: hex = (0xB14D14, 0xDA702C)
        case .type: hex = (0x876601, 0xD0A215)
        case .prop: hex = (0x205EA6, 0x5892C5)
        case .num: hex = (0x5E409D, 0x9184CB)
        case .meta: hex = (0xA02F6F, 0xD26CA0)
        }
        let value = isDark ? hex.dark : hex.light
        return Color(
            red: Double(value >> 16 & 0xFF) / 255, green: Double(value >> 8 & 0xFF) / 255, blue: Double(value & 0xFF) / 255
        )
    }
}
