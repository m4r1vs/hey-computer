import SwiftUI

// What all apps share of Computer's face and its wave: `assets/face.json` and `assets/turn.json`. What
// only the drawing of this app needs is a constant where it is used. Lengths of the face are parts of
// its width, or units of the glyph, and all others are points. Angles are degrees, times are in the unit
// of their names.

enum Look {
    static let face: FaceLook = read(PackageResources.face_json)
    static let turn: TurnLook = read(PackageResources.turn_json)

    private static func read<T: Decodable>(_ bytes: [UInt8]) -> T {
        // Part of the program, and read by a test.
        try! JSONDecoder().decode(T.self, from: Data(bytes))
    }
}

public enum Mood: String, Decodable, CodingKeyRepresentable, Sendable {
    case asleep, calm, reading, listening, asking, braced, surprised, happy, beaming, offended, sulking, puzzled, rueful
    case thinking, speaking
}

struct FaceLook: Decodable, Sendable {
    /// The eyes and brows of the icon.
    struct Glyph: Decodable, Sendable {
        let middle: CGPoint
        /// The part of the face that is as wide as `width`.
        let width, part: Double
        let eyes: [CGPoint]
        let ringRadius, ringWidth, pupilRadius, pupilReach, browHeight: Double
        let leftBrow, rightBrow: String
    }

    /// `lifts` are the brows, `frown` turns their inner ends down, `open` is the height of the pupils, `tilt`
    /// turns the whole face, and by `voice` the brows go up at the loudest.
    struct MoodLook: Decodable, Sendable { let lifts: [Double]; let frown, open, tilt, voice: Double }
    /// For so long it looks like that, and then goes on to the next one.
    struct Beat: Decodable, Sendable { let mood: Mood; let ms: Double; let look: CGPoint }
    struct Reactions: Decodable, Sendable { let nod, surprise, offence: [Beat] }
    struct Springs: Decodable, Sendable { let pupils, brows, lean, mood, quick, near, drift: SpringLook }

    struct Life: Decodable, Sendable {
        let blinkEveryMs: [Double]
        let blinkCloseMs, blinkOpenMs: Double
        let glanceWaitMs, glanceHoldMs: [Double]
        let glances: [CGPoint]
        let ponderMs: [Double]
        let ponders: [CGPoint]
        let restAfterMs, turnMs, shapeMs, answerMs, puzzledMs: Double
    }

    /// Into the wave and out of it.
    struct Jump: Decodable, Sendable { let gravity, clear, beside, deep, crouchMs, turn, swellMs, lean, hop: Double }

    let glyph: Glyph
    let moods: [Mood: MoodLook]
    let reactions: Reactions
    let springs: Springs
    let life: Life
    let jump: Jump
    /// Distances from the middle, clockwise from the right.
    let outlines: [String: [Double]]
}

struct SpringLook: Decodable, Equatable, Sendable {
    let damping, stiffness: Double

    var spring: Spring { Spring(mass: 1, stiffness: stiffness, damping: 2 * damping * stiffness.squareRoot()) }
}

/// Some keys of the file are for the flat wave of the other apps.
struct TurnLook: Decodable, Sendable {
    struct Wave: Decodable, Sendable { let startMs, crossingMs: Double; let jump: Jump }
    /// What a step does to the crest.
    struct Jump: Decodable, Sendable { let height, velocity, damping, stiffness: Double }
    struct Flow: Decodable, Sendable { let running, drifting, glide: Double }
    struct Vessel: Decodable, Sendable { let speed, pull, damping, stopped, give, most, least, listening: Double }
    /// Each of `lifts` is a place beside the middle, a width and a height, and `push` a width and a speed.
    struct Splash: Decodable, Sendable { let lifts: [[Double]]; let push: [Double] }
    struct Bump: Decodable, Sendable { let height, width: Double }
    struct Splashes: Decodable, Sendable { let `in`, swell, out: Splash; let `catch`: Bump }
    struct Voice: Decodable, Sendable { let loud, rippleMs, steady, floodMs, ebbMs: Double }
    struct NeedsYou: Decodable, Sendable { let light, dark: NeedsYouColors }

    let wave: Wave
    let flow: Flow
    let vessel: Vessel
    let splash: Splashes
    let step: Bump
    let voice: Voice
    let needsYou: NeedsYou
}

/// The color of "Needs your input": violet, the same on every wallpaper.
public struct NeedsYouColors: Decodable, Sendable {
    private let _mark, _markInk, _sign, _signInk, _tint, _row, _paper, _paperInk: HexColor

    private enum CodingKeys: String, CodingKey {
        case _mark = "mark", _markInk = "markInk", _sign = "sign", _signInk = "signInk"
        case _tint = "tint", _row = "row", _paper = "paper", _paperInk = "paperInk"
    }

    /// On a card: what Computer's mark and the main answer are made of.
    public var mark: Color { _mark.color }
    public var markInk: Color { _markInk.color }
    /// A mark on any other surface.
    public var sign: Color { _sign.color }
    public var signInk: Color { _signInk.color }
    /// In the glass of a card, and of a row, which is smaller and has more of it.
    public var tint: Color { _tint.color }
    public var row: Color { _row.color }
    /// A card on a page.
    public var paper: Color { _paper.color }
    public var paperInk: Color { _paperInk.color }

    public static func colors(_ scheme: ColorScheme) -> Self { scheme == .dark ? Look.turn.needsYou.dark : Look.turn.needsYou.light }
}

/// `#rrggbb` or `#rrggbbaa`.
private struct HexColor: Decodable {
    let color: Color

    init(from decoder: any Decoder) throws {
        let text = try decoder.singleValueContainer().decode(String.self)
        guard text.hasPrefix("#"), text.count == 7 || text.count == 9, let number = UInt32(text.dropFirst(), radix: 16) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "\(text) is not a color"))
        }
        let rgba = text.count == 7 ? number << 8 | 0xff : number
        func part(_ shift: UInt32) -> Double { Double(rgba >> shift & 0xff) / 255 }
        color = Color(red: part(24), green: part(16), blue: part(8), opacity: part(0))
    }
}
