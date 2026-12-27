import Foundation

/// Finds things in a part's HTML.
///
/// The renderer escapes every `<` of the text, also in attributes, so a tag with
/// just these letters is one that it wrote itself. A `"` in running text is not
/// escaped: look for an attribute only behind its tag.
///
/// All of it goes by bytes. Swift compares strings by what a reader sees as one
/// character, and some join the one before them: `&quot;` before a U+FE0F would
/// not be found, nor a tag behind a U+0600.
public enum MarkdownSource {
    static let detailsTag = "<details class=\"md-details\""
    static let linkTag = "<a href=\""
    static let codeTag = "<div class=\"code-block\" data-code-index=\""

    typealias Bytes = ArraySlice<UInt8>

    static func detailsCount(_ html: String) -> Int {
        var rest = Array(html.utf8)[...]
        var count = 0
        while let tag = find(detailsTag, in: rest) {
            count += 1
            rest = rest[tag.upperBound...]
        }
        return count
    }

    /// Code block `number` of the answer, if it is in `html`.
    static func codeBlock(_ number: Int, in html: String) -> CodeBlock? {
        guard let tag = codeTag(number, in: Array(html.utf8)[...]),
              let lang = attribute("data-lang", in: tag),
              let source = attribute("data-raw", in: tag)
        else { return nil }
        return CodeBlock(number: number, lang: string(lang), source: string(withLineFeeds(source)))
    }

    static func isRunnable(_ number: Int, in html: String) -> Bool {
        guard let tag = codeTag(number, in: Array(html.utf8)[...]),
              let runnable = attribute("data-runnable", in: tag)
        else { return false }
        return runnable.elementsEqual("true".utf8)
    }

    /// Whether `source` is byte for byte what the page shows. Two strings that are
    /// equal in Swift can be two commands. Only line ends at the very end may
    /// differ, as the renderer shows no line behind the last one.
    static func isShown(_ source: String, as shown: String) -> Bool {
        func compared(_ text: String) -> ArraySlice<UInt8> {
            var bytes = withLineFeeds(Array(text.utf8))[...]
            while bytes.last == UInt8(ascii: "\n") { bytes.removeLast() }
            return bytes
        }
        return compared(source) == compared(shown)
    }

    /// The address and the text of the link to `href`, if the part has one. Of
    /// several it is the one with that text.
    static func link(to href: String, text: String, in html: String) -> (href: String, text: String)? {
        let links = links(in: html).filter { $0.href.utf8.elementsEqual(href.utf8) }
        return links.first { $0.text.utf8.elementsEqual(text.utf8) } ?? links.first
    }

    static func links(in html: String) -> [(href: String, text: String)] {
        var rest = Array(html.utf8)[...]
        var links: [(href: String, text: String)] = []
        while let tag = find(linkTag, in: rest) {
            rest = rest[tag.upperBound...]
            guard let quote = rest.firstIndex(of: UInt8(ascii: "\"")),
                  let open = rest[quote...].firstIndex(of: UInt8(ascii: ">")),
                  let close = find("</a>", in: rest[open...])
            else { break }
            let inside = withoutTags(rest[(open + 1)..<close.lowerBound])
            links.append((
                href: string(unescape(rest[..<quote])),
                text: string(unescape(inside[...])).trimmingCharacters(in: .whitespacesAndNewlines)
            ))
            rest = rest[close.upperBound...]
        }
        return links
    }

    /// What a reader sees of `html`, each block on a line of its own.
    public static func text(in html: String) -> String {
        let inline: Set<String> = ["a", "b", "code", "del", "em", "i", "mark", "s", "span", "strong", "sub", "sup"]
        var rest = Array(html.utf8)[...]
        var out: [UInt8] = []
        while let open = rest.firstIndex(of: UInt8(ascii: "<")) {
            out += unescape(rest[..<open])
            guard let close = rest[open...].firstIndex(of: UInt8(ascii: ">")) else { return string(out) }
            let name = rest[(open + 1)..<close].drop { $0 == UInt8(ascii: "/") }.prefix { $0 > UInt8(ascii: " ") && $0 != UInt8(ascii: "/") }
            if !inline.contains(string(Array(name))), out.last.map({ $0 != UInt8(ascii: "\n") }) ?? false { out.append(UInt8(ascii: "\n")) }
            rest = rest[(close + 1)...]
        }
        return string(out + unescape(rest))
    }

    /// Whether the footnote that a link names is defined in `html`.
    public static func defines(footnote label: String, in html: String) -> Bool {
        find("<div class=\"footnote-definition\" id=\"\(escape(label))\"", in: Array(html.utf8)[...]) != nil
    }

    // MARK: Bytes

    private static func find(_ token: String, in bytes: Bytes) -> Range<Int>? {
        let token = Array(token.utf8)
        var start = bytes.startIndex
        while let first = bytes[start...].firstIndex(of: token[0]) {
            if bytes[first...].starts(with: token) { return first..<(first + token.count) }
            start = first + 1
        }
        return nil
    }

    /// The rest of the tag of code block `number`.
    private static func codeTag(_ number: Int, in html: Bytes) -> Bytes? {
        guard let tag = find("\(codeTag)\(number)\"", in: html),
              let end = html[tag.upperBound...].firstIndex(of: UInt8(ascii: ">"))
        else { return nil }
        return html[tag.upperBound..<end]
    }

    private static func attribute(_ name: String, in tag: Bytes) -> [UInt8]? {
        guard let start = find(" \(name)=\"", in: tag)?.upperBound,
              let end = tag[start...].firstIndex(of: UInt8(ascii: "\""))
        else { return nil }
        return unescape(tag[start..<end])
    }

    private static func string(_ bytes: [UInt8]) -> String {
        String(decoding: bytes, as: UTF8.self)
    }

    /// The renderer writes each line of code as an element, so that a page does
    /// not show which line ending it had.
    private static func withLineFeeds(_ bytes: some Collection<UInt8>) -> [UInt8] {
        var out: [UInt8] = []
        for byte in bytes {
            if byte == UInt8(ascii: "\n"), out.last == UInt8(ascii: "\r") { out.removeLast() }
            out.append(byte)
        }
        return out
    }

    private static func withoutTags(_ bytes: Bytes) -> [UInt8] {
        var isInTag = false
        return bytes.filter { byte in
            if byte == UInt8(ascii: "<") { isInTag = true }
            defer { if byte == UInt8(ascii: ">") { isInTag = false } }
            return !isInTag
        }
    }

    /// As `escape_html` of pulldown-cmark, which writes the footnotes.
    private static func escape(_ text: String) -> String {
        var out = String.UnicodeScalarView()
        for scalar in text.unicodeScalars {
            switch scalar {
            case "&": out.append(contentsOf: "&amp;".unicodeScalars)
            case "<": out.append(contentsOf: "&lt;".unicodeScalars)
            case ">": out.append(contentsOf: "&gt;".unicodeScalars)
            case "\"": out.append(contentsOf: "&quot;".unicodeScalars)
            default: out.append(scalar)
            }
        }
        return String(out)
    }

    /// All that the renderer writes: it leaves every other character as it is.
    private static let entities: [(name: [UInt8], byte: UInt8)] = [
        ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&#x27;", "'"), ("&amp;", "&"),
    ].map { (Array($0.0.utf8), UInt8(ascii: $0.1)) }

    private static func unescape(_ bytes: Bytes) -> [UInt8] {
        var out: [UInt8] = []
        out.reserveCapacity(bytes.count)
        var rest = bytes
        while let byte = rest.first {
            if byte == UInt8(ascii: "&"), let entity = entities.first(where: { rest.starts(with: $0.name) }) {
                out.append(entity.byte)
                rest = rest.dropFirst(entity.name.count)
            } else {
                out.append(byte)
                rest = rest.dropFirst()
            }
        }
        return out
    }
}
