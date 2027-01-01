import Foundation

/// A language that is spoken to Computer.
public enum SpokenLanguage: String, CaseIterable, Sendable {
    case de, en

    public var locale: Locale { Locale(identifier: self == .de ? "de-DE" : "en-US") }
}

/// Two recognisers hear every hold, one for each language. This says which of them was right.
struct LanguageChoice {
    /// What one of them has understood so far.
    struct Heard: Equatable, Sendable {
        private(set) var final = ""
        private(set) var live = ""
        private var liveConfidence: Double?
        private var finalConfidence: (sum: Double, letters: Double) = (0, 0)

        static func == (one: Self, other: Self) -> Bool { one.final == other.final && one.live == other.live }

        /// From 0 to 1, by letter. Nil before the last result, which alone has one.
        var confidence: Double? {
            var (sum, letters) = finalConfidence
            if let liveConfidence {
                sum += liveConfidence * Double(live.count)
                letters += Double(live.count)
            }
            return letters > 0 ? sum / letters : nil
        }

        /// A result takes the place of the last one that was not final.
        mutating func take(_ text: String, isFinal: Bool, confidence: Double?) {
            if isFinal {
                final += text
                if let confidence {
                    finalConfidence.sum += confidence * Double(text.count)
                    finalConfidence.letters += Double(text.count)
                }
            }
            live = isFinal ? "" : text
            liveConfidence = isFinal ? nil : confidence
        }

        /// The last result is often not marked as final, so both parts count.
        var text: String { (final + live).trimmingCharacters(in: .whitespacesAndNewlines) }
    }

    /// Closer than this, the confidence says nothing.
    static let margin = 0.1

    /// The language of the last request. People go on in the one that they speak.
    private(set) var last: SpokenLanguage
    private var heard: [SpokenLanguage: Heard] = [:]

    init(last: SpokenLanguage) { self.last = last }

    mutating func take(_ text: String, isFinal: Bool, confidence: Double?, from language: SpokenLanguage) {
        heard[language, default: Heard()].take(text, isFinal: isFinal, confidence: confidence)
    }

    /// While somebody speaks there is no confidence to go by.
    var now: Heard? { (heard[last].flatMap { $0.text.isEmpty ? nil : $0 }) ?? heard.values.first { !$0.text.isEmpty } }

    /// At the end.
    var winner: (language: SpokenLanguage, text: String)? {
        let some = heard.filter { !$0.value.text.isEmpty }
        guard let best = some.max(by: { ($0.value.confidence ?? 0) < ($1.value.confidence ?? 0) }) else { return nil }
        if let same = some[last], (best.value.confidence ?? 0) - (same.confidence ?? 0) < Self.margin {
            return (last, same.text)
        }
        return (best.key, best.value.text)
    }
}
