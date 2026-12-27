import Foundation

/// An answer in the order in which it is read: its Markdown in parts, and its
/// cards between them. See `src/viewer_core/segments.rs`.
public enum AnswerSegment: Equatable, Sendable {
    case markdown(Markdown)
    /// The card of the widget with this id.
    case card(id: String, widgetID: String)

    /// What `MarkdownPart` is made of.
    public struct Markdown: Equatable, Sendable {
        public struct Heading: Equatable, Sendable {
            public var level: Int
            public var text: String
        }

        public var id: String
        public var html: String
        public var text: String
        public var isFirst: Bool
        /// The kind of the block above in the same answer, by its name.
        public var after: String?
        public var headings: [Heading]
    }

    /// For HTML that did not come in parts. `text` is what a reader sees of it.
    public static func whole(_ html: String, text: String, widgets: [String]) -> [AnswerSegment] {
        let cards = widgets.map { AnswerSegment.card(id: "c:\($0)", widgetID: $0) }
        guard !html.isEmpty else { return cards }
        return [.markdown(Markdown(id: "m0", html: html, text: text, isFirst: true, after: nil, headings: []))] + cards
    }

    /// Those of a message whose answer has the widgets `widgets`. `nil` if it has
    /// none, as from an older bridge: then only the whole HTML is there.
    ///
    /// A segment that cannot be read is left out, and a card that no segment names
    /// comes last, so that nothing newer than this app costs a card.
    public static func list(_ raw: AnyCodable?, widgets: [String]) -> [AnswerSegment]? {
        guard let raw = raw?.arrayValue else { return nil }
        var missing = widgets
        var segments = raw.compactMap { raw -> AnswerSegment? in
            guard let id = raw["id"]?.stringValue else { return nil }
            switch raw["type"]?.stringValue {
            case "markdown":
                guard let html = raw["html"]?.stringValue else { return nil }
                return .markdown(Markdown(
                    id: id, html: html, text: raw["text"]?.stringValue ?? "",
                    isFirst: raw["first"]?.boolValue ?? false, after: raw["after"]?.stringValue,
                    headings: (raw["headings"]?.arrayValue ?? []).compactMap { heading in
                        guard let level = heading["level"]?.intValue, let text = heading["text"]?.stringValue else { return nil }
                        return Markdown.Heading(level: level, text: text)
                    }
                ))
            case "card":
                guard let widget = raw["widgetId"]?.stringValue, let index = missing.firstIndex(of: widget) else { return nil }
                missing.remove(at: index)
                return .card(id: id, widgetID: widget)
            default:
                return nil
            }
        }
        segments += missing.map { .card(id: "c:\($0)", widgetID: $0) }
        return segments
    }
}
