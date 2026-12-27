import Foundation

/// Everything a page can say. The texts in it are what the page shows where the
/// reader clicked. They are only compared with the HTML that the page was given,
/// so whatever takes over a page can at most press what is in there.
enum PageMessage: Equatable {
    /// The style sheets and fonts are there, and the page takes content.
    case ready
    /// The height of the part, whatever share of it this page shows.
    case height(generation: Int, CGFloat)
    /// The content of this generation is on the page's layer.
    case painted(generation: Int)
    case details(generation: Int, number: Int, isOpen: Bool)
    case code(generation: Int, CodeButton, number: Int, shown: String)
    case link(generation: Int, LinkUse, href: String, text: String)
    /// Scroller `index` of the part was moved sideways.
    case pan(generation: Int, index: Int, left: CGFloat)

    enum CodeButton: String {
        case copy, run, ask, dismiss
    }

    enum LinkUse: String {
        /// A link within the answer.
        case follow
        /// The button beside a link to an article.
        case send
    }

    init?(_ body: Any) {
        guard let body = body as? [String: Any], let type = body["type"] as? String else { return nil }
        func number(_ key: String) -> Int? {
            guard let value = double(key), value == value.rounded(), (0...1e9).contains(value) else { return nil }
            return Int(value)
        }
        func double(_ key: String) -> Double? {
            guard let value = body[key] as? NSNumber, value.doubleValue.isFinite else { return nil }
            return value.doubleValue
        }
        if type == "ready" {
            self = .ready
            return
        }
        guard let generation = number("generation") else { return nil }
        switch type {
        case "height":
            guard let height = double("height"), (0...1e7).contains(height) else { return nil }
            self = .height(generation: generation, height)
        case "painted":
            self = .painted(generation: generation)
        case "details":
            guard let index = number("number"), let isOpen = body["open"] as? Bool else { return nil }
            self = .details(generation: generation, number: index, isOpen: isOpen)
        case "code":
            guard let index = number("number"),
                  let button = (body["button"] as? String).flatMap(CodeButton.init),
                  let shown = body["shown"] as? String
            else { return nil }
            self = .code(generation: generation, button, number: index, shown: shown)
        case "link":
            guard let use = (body["use"] as? String).flatMap(LinkUse.init),
                  let href = body["href"] as? String,
                  let text = body["text"] as? String
            else { return nil }
            self = .link(generation: generation, use, href: href, text: text)
        case "pan":
            guard let index = number("index"), let left = double("left"), (0...1e6).contains(left) else { return nil }
            self = .pan(generation: generation, index: index, left: left)
        default:
            return nil
        }
    }

    var generation: Int? {
        switch self {
        case .ready: nil
        case .height(let generation, _), .painted(let generation), .details(let generation, _, _),
             .code(let generation, _, _, _), .link(let generation, _, _, _), .pan(let generation, _, _):
            generation
        }
    }
}
