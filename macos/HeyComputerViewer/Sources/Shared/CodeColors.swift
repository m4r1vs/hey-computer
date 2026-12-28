import Foundation

/// How code looks: `assets/code.json`, which every host reads. A page of an answer has
/// it from `viewer.css`, a card from here.
public struct CodeColors: Equatable, Sendable {
    public struct Look: Decodable, Equatable, Sendable {
        /// `#rrggbb`
        public let light: String
        public let dark: String
        public let italic: Bool?
        public let bold: Bool?

        /// Red, green and blue, each from 0 to 1.
        public func rgb(isDark: Bool) -> [Double] {
            let value = Self.number(isDark ? dark : light) ?? 0
            return [16, 8, 0].map { Double(value >> $0 & 0xFF) / 255 }
        }

        fileprivate static func number(_ color: String) -> Int? {
            color.count == 7 && color.hasPrefix("#") ? Int(color.dropFirst(), radix: 16) : nil
        }
    }

    public struct Unfit: Error {}

    private let looks: [CodeToken: Look]

    /// Without colors, for an app that does not find the file.
    public init() { looks = [:] }

    public init(data: Data) throws {
        let named = try JSONDecoder().decode([String: Look].self, from: data)
        looks = try CodeToken.allCases.reduce(into: [:]) { looks, token in
            guard let look = named[token.rawValue], Look.number(look.light) != nil, Look.number(look.dark) != nil
            else { throw Unfit() }
            looks[token] = look
        }
    }

    public subscript(token: CodeToken) -> Look? { looks[token] }
}
