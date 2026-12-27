import Foundation

/// One part of an answer's Markdown, as `render_answer` of `crates/hc-markdown`
/// cuts it. Its HTML was written by our own renderer, but around text of a model
/// that reads untrusted pages: nothing here trusts what the text says.
public struct MarkdownPart: Equatable, Sendable {
    /// Without the `markdown-content` element that belongs around it.
    public var html: String
    /// The same without markup, as `render_answer` gives it: what is shown if no
    /// page can show the HTML.
    public var text: String
    /// The first Markdown of the answer, which alone may have a drop cap.
    public var isFirst: Bool
    /// Whether it has one also where the reader has not asked for them, as a morning brief.
    public var hasDropCap: Bool
    /// The last block of the part before, if nothing stands between the two.
    public var after: BlockKind?
    /// The headings above whose sections this goes on with, outermost first.
    public var headings: [OpenHeading]
    /// How many `<details>` the answer has before this part. With it, their
    /// numbers count through the whole answer, so that a cut that moves while
    /// the answer is written changes none of them.
    public var detailsBefore: Int

    public init(
        html: String,
        text: String,
        isFirst: Bool = true,
        hasDropCap: Bool = false,
        after: BlockKind? = nil,
        headings: [OpenHeading] = [],
        detailsBefore: Int = 0
    ) {
        self.html = html
        self.text = text
        self.isFirst = isFirst
        self.hasDropCap = hasDropCap
        self.after = after
        self.headings = headings
        self.detailsBefore = detailsBefore
    }

    /// The same names as `BlockKind` in Rust.
    public enum BlockKind: String, Codable, Sendable, CaseIterable {
        case heading, paragraph, rule, list, quote, callout, details, code, table, math, footnote
    }

    public struct OpenHeading: Codable, Equatable, Sendable {
        public var level: Int
        public var text: String

        public init(level: Int, text: String) {
            self.level = level
            self.text = text
        }
    }

    /// Fills in `detailsBefore` for the parts of one answer, in their order.
    public static func numbered(_ parts: [MarkdownPart]) -> [MarkdownPart] {
        var before = 0
        return parts.map { part in
            var part = part
            part.detailsBefore = before
            before += MarkdownSource.detailsCount(part.html)
            return part
        }
    }
}

/// What the reader did to a part, or started from it. It outlives the page that
/// shows the part, so it belongs to the conversation. All numbers count through
/// the whole answer, so one value serves every part of it.
public struct PartState: Equatable, Sendable {
    /// Which `<details>` are open, by number, where the reader has changed it.
    public var details: [Int: Bool]
    /// The last run of each code block, by its number.
    public var runs: [Int: CodeRun]
    /// Links sent to the reMarkable, by address.
    public var remarkable: [String: SendState]

    public init(
        details: [Int: Bool] = [:],
        runs: [Int: CodeRun] = [:],
        remarkable: [String: SendState] = [:]
    ) {
        self.details = details
        self.runs = runs
        self.remarkable = remarkable
    }
}

public enum CodeRun: Equatable, Sendable {
    case running
    case finished(Result)

    public struct Result: Equatable, Sendable {
        public enum End: Equatable, Sendable {
            case exit(Int)
            case denied, timedOut, cancelled
        }

        public var end: End
        public var stdout: String
        public var stderr: String
        public var durationMs: Int?

        public init(end: End, stdout: String = "", stderr: String = "", durationMs: Int? = nil) {
            self.end = end
            self.stdout = stdout
            self.stderr = stderr
            self.durationMs = durationMs
        }
    }
}

public enum SendState: Equatable, Sendable {
    case sending
    case sent(String)
    case failed(String)
}

/// What a click in a part asks for. Every text in it was read from the HTML that
/// the app gave to the page, never from what the page said. Code is byte for byte
/// what the reader saw in the block at the click, but for its line endings.
public enum PartAction: Equatable, Sendable {
    case copy(CodeBlock)
    /// The app has to show all of the code before it runs it.
    case run(CodeBlock)
    /// Fill the composer with the output of this block's last run.
    case askAboutOutput(CodeBlock)
    case dismissOutput(Int)
    case sendToRemarkable(url: URL, title: String)
    /// A footnote, which may be defined in another part of the answer:
    /// see `MarkdownSource.defines`.
    case footnote(String)
    case open(URL)
    case details(Int, isOpen: Bool)
}

public struct CodeBlock: Equatable, Sendable {
    /// Counts through the whole answer.
    public let number: Int
    public let lang: String
    public let source: String
}
