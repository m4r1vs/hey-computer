import AppKit
import SwiftUI

/// The font of the large numbers and names that a card is about: Reforma 1969, which must be installed.
/// All else in a card, and these too without it, are in the font of the system. A card has no third font.
///
/// The app does not bring Reforma with it. Its capitals are 0.75 em high (0.7 in the font of the
/// system) and its small letters 0.49 em. Its lines ask for 1.42 em, so whoever uses it says how high they are.
enum DisplayFont {
    static let family = "Reforma1969"

    /// A name has the letters of the answers (`font-feature-settings` in `viewer.css`). The numbers of Reforma stand
    /// on and below the line as small letters do: `isNumber` has them as high as capitals, and a 0 that is no O.
    static func font(_ size: CGFloat, _ weight: NSFont.Weight, isNumber: Bool = false, family: String = family) -> NSFont {
        let face = weight >= .bold ? "Negra" : weight >= .medium ? "Gris" : "Blanca"
        guard let font = NSFont(name: "\(family)-\(face)", size: size) else { return .systemFont(ofSize: size, weight: weight) }
        let attributes: [NSFontDescriptor.AttributeName: Any] = [
            // An arrow, which it has not.
            .cascadeList: [NSFont.systemFont(ofSize: size, weight: weight).fontDescriptor],
            .featureSettings: (isNumber ? ["lnum"] : ["liga", "dlig", "salt", "ss07"]).map {
                [kCTFontOpenTypeFeatureTag as String: $0, kCTFontOpenTypeFeatureValue as String: 1] as [String: Any]
            },
        ]
        return NSFont(descriptor: font.fontDescriptor.addingAttributes(attributes), size: size) ?? font
    }

    /// For a name. Reforma has the letters of Western Europe only, and a word with one letter of another font
    /// looks broken, so such a name is in the font of the system as a whole.
    static func font(for name: String, _ size: CGFloat, _ weight: NSFont.Weight, family: String = family) -> NSFont {
        let font = font(size, weight, family: family), letters = font.coveredCharacterSet
        let hasAll = name.precomposedStringWithCanonicalMapping.unicodeScalars
            .allSatisfy { !$0.properties.isAlphabetic || letters.contains($0) }
        return hasAll ? font : .systemFont(ofSize: size, weight: weight)
    }

    /// How far above its line the middle of what is drawn is.
    static func middle(of sign: String, _ font: NSFont) -> CGFloat {
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: sign, attributes: [.font: font]))
        return CTLineGetBoundsWithOptions(line, .useGlyphPathBounds).midY
    }
}

extension Font {
    init(_ font: NSFont) { self.init(font as CTFont) }

    /// For the title of a page, as large as `largeTitle`.
    public static func pageTitle(_ title: String) -> Font {
        Font(DisplayFont.font(for: title, NSFont.preferredFont(forTextStyle: .largeTitle).pointSize, .bold))
    }
}

/// Gives a line of text the height that its ink has, whatever its font asks for.
struct OnItsLine: Layout {
    /// From the line that the text stands on.
    let above: CGFloat
    var below: CGFloat = 0

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        CGSize(width: subviews.first?.sizeThatFits(.unspecified).width ?? 0, height: above + below)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard let text = subviews.first else { return }
        let line = text.dimensions(in: .unspecified)[.firstTextBaseline]
        text.place(at: CGPoint(x: bounds.minX, y: bounds.minY + above - line), proposal: .unspecified)
    }

    func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) -> CGFloat? {
        guide == .firstTextBaseline || guide == .lastTextBaseline ? bounds.minY + above : nil
    }
}
