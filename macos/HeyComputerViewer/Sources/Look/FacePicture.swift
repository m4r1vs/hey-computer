import SwiftUI

/// How a `Face` looks at one moment: the outline of its body, and its eyes and brows as one path, in points
/// around its middle and with y going down.
struct FacePicture {
    // How far each thing moves it: parts of its width, units of the glyph for the brows, and degrees.
    private static let easing = (far: 0.45, near: 0.16, lean: 0.6)
    private static let leaning = (body: 0.018, eyes: 0.05, turn: 3.5)
    private static let brow = (sideways: 24.0, down: 55.0, raise: 50.0, raiseTurn: 7.0, lowerTurn: 5.0)
    private static let voiceGrows = 0.07
    private static let pressing = (away: 0.035, flat: 0.13, wide: 0.07, dent: 0.09, dentWidth: 0.5)
    private static let brows = (left: Path(path(Look.face.glyph.leftBrow)), right: Path(path(Look.face.glyph.rightBrow)))

    let size: Double
    /// Around the middle of the body, which is not that of the face while it leans.
    let body: CGPath
    let middle: CGPoint
    let eyes: CGPath
    /// Of the body, whose outline goes a little beyond it here and there.
    let radius: Double

    /// `form` is what a jump does to all of it, and `trunk` how much there is of the body.
    init(_ face: Face, size: Double, _ form: CGAffineTransform = .identity, trunk: Double = 1) {
        self.size = size
        let grown = 1 + Self.voiceGrows * face.loud.value, press = face.press.value
        let pushed = CGPoint(x: face.pressPoint.x, y: face.pressPoint.y - Face.pressBelow)
        let away = -Self.pressing.away * press / max(0.01, hypot(pushed.x, pushed.y))
        let lean = Self.direction(face.lean.value, Self.easing.lean)
        let whole = form.scaledBy(x: size * grown, y: size * grown).translatedBy(x: pushed.x * away, y: pushed.y * away)
        middle = CGPoint(x: lean.x * Self.leaning.body, y: lean.y * Self.leaning.body).applying(whole)
        radius = 0.46 * size * grown * trunk * (abs(form.a * form.d - form.b * form.c)).squareRoot()
        body = Self.body(face, CGAffineTransform(a: whole.a, b: whole.b, c: whole.c, d: whole.d, tx: 0, ty: 0).scaledBy(x: trunk, y: trunk), from: atan2(pushed.y, pushed.x))
        // They lie in front of the body, so they go further.
        eyes = Self.eyes(
            face, whole.translatedBy(x: lean.x * Self.leaning.eyes, y: lean.y * Self.leaning.eyes)
                .rotated(by: (face.tilt.value + lean.x * Self.leaning.turn) * .pi / 180)
        )
    }

    /// The direction to a point, 1 long at most: it gets there slowly, so that near things still make a difference.
    private static func direction(_ point: CGPoint, _ ease: Double) -> CGPoint {
        let far = (point.x * point.x + point.y * point.y + ease * ease).squareRoot()
        return CGPoint(x: point.x / far, y: point.y / far)
    }

    private static func body(_ face: Face, _ trunk: CGAffineTransform, from pushed: Double) -> CGPath {
        let press = face.press.value, spin = face.turned * 2 * .pi
        let shape = trunk.rotated(by: pushed).scaledBy(x: 1 - pressing.flat * press, y: 1 + pressing.wide * press)
            .rotated(by: spin - pushed)
        let dent = pressing.dent * press * min(1, hypot(face.pressPoint.x, face.pressPoint.y) * 2)
        let radii = Look.face.outlines["cookie9"]!, count = radii.count
        let points = radii.enumerated().map { index, radius in
            let angle = Double(index) * 2 * .pi / Double(count), off = angle - (pushed - spin)
            let far = dent == 0 ? radius : radius - dent * bell(atan2(sin(off), cos(off)), pressing.dentWidth)
            return CGPoint(x: cos(angle) * far, y: sin(angle) * far)
        }
        func between(_ a: CGPoint, _ b: CGPoint) -> CGPoint { CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2) }
        let path = CGMutablePath()
        path.move(to: between(points[count - 1], points[0]), transform: shape)
        for (index, point) in points.enumerated() {
            path.addQuadCurve(to: between(point, points[(index + 1) % count]), control: point, transform: shape)
        }
        path.closeSubpath()
        return path
    }

    /// The eyes and brows are those of the icon: they are moved, never bent.
    private static func eyes(_ face: Face, _ front: CGAffineTransform) -> CGPath {
        let glyph = Look.face.glyph, unit = glyph.part / glyph.width
        let front = front.scaledBy(x: unit, y: unit).translatedBy(x: -glyph.middle.x, y: -glyph.middle.y)
        let near = max(0, min(1, face.near.value)), wide = max(0.05, min(1.1, face.open.value * face.blink.value))
        let look = direction(face.brows.value, easing.far), pupils = face.pupils.value
        // What is left of a voice when the mood has changed is that of somebody who listened.
        let voice = [face.shownMood, .listening].lazy.map { Look.face.moods[$0]!.voice }.first { $0 > 0 } ?? 0
        let path = CGMutablePath()
        for (eye, side, brow, lift) in [
            (glyph.eyes[0], -1.0, brows.left, face.leftLift.value), (glyph.eyes[1], 1.0, brows.right, face.rightLift.value),
        ] {
            // The brow on the side it looks to goes higher, and turns.
            let raised = max(0, look.x * side)
            let turned = raised * Self.brow.raiseTurn - max(0, look.y) * Self.brow.lowerTurn - face.frown.value
            path.addPath(brow.cgPath, transform: front
                .translatedBy(
                    x: look.x * Self.brow.sideways,
                    y: look.y * Self.brow.down - raised * Self.brow.raise - lift - voice * face.loud.value
                )
                .translatedBy(x: eye.x, y: glyph.browHeight).rotated(by: side * turned * .pi / 180)
                .translatedBy(x: -eye.x, y: -glyph.browHeight))
            // From the middle of the face for what is far away, so that the eyes are parallel, and from the eye
            // itself for a pointer right in front of it.
            let pupil = direction(
                CGPoint(x: pupils.x - (eye.x - glyph.middle.x) * unit * near, y: pupils.y - (eye.y - glyph.middle.y) * unit * near),
                mix(easing.far, easing.near, near)
            )
            func circle(_ radius: Double, high: Double = 1) -> CGPath {
                CGPath(ellipseIn: CGRect(x: -radius, y: -radius * high, width: 2 * radius, height: 2 * radius * high), transform: nil)
            }
            let middle = front.translatedBy(x: eye.x, y: eye.y)
            path.addPath(
                circle(glyph.ringRadius).copy(strokingWithWidth: glyph.ringWidth, lineCap: .butt, lineJoin: .round, miterLimit: 1),
                transform: middle
            )
            path.addPath(
                circle(glyph.pupilRadius, high: wide),
                transform: middle.translatedBy(x: pupil.x * glyph.pupilReach, y: pupil.y * glyph.pupilReach)
            )
        }
        return path
    }

    /// Of a path in SVG, of which the file has `M`, `C` and `Z`.
    private static func path(_ text: String) -> CGPath {
        let path = CGMutablePath(), scanner = Scanner(string: text)
        scanner.charactersToBeSkipped = CharacterSet(charactersIn: ", ")
        func point() -> CGPoint { CGPoint(x: scanner.scanDouble()!, y: scanner.scanDouble()!) }
        while let command = scanner.scanCharacter() {
            switch command {
            case "M": path.move(to: point())
            case "C":
                let (first, second) = (point(), point())
                path.addCurve(to: point(), control1: first, control2: second)
            default: path.closeSubpath()
            }
        }
        return path
    }
}

// MARK: - Glass

extension FacePicture {
    struct Glass: Equatable {
        let isDark: Bool
        /// There is a breath of it in the glass, so that it belongs to this wallpaper.
        let accent: CGColor
        /// It lies on a page and not on a picture, where the glass has to carry the eyes alone.
        let isOnPaper: Bool

        /// The color of the eyes, as of words on glass.
        var ink: CGColor { isDark ? .gray(1, 0.92) : .gray(0, 0.84) }
    }

    // In contexts whose y goes down and whose origin is the middle. `scale` is how many pixels a point has.

    /// The bead without its eyes and what shines through it.
    func drawBody(_ glass: Glass, in context: CGContext, scale: Double) {
        let isDark = glass.isDark, r = radius
        let all = CGRect(x: -size, y: -size, width: 2 * size, height: 2 * size)
        // Its shadow on what is behind it. Only outside: glass has no dark inside.
        context.saveGState()
        context.addRect(all)
        context.addPath(body)
        context.clip(using: .evenOdd)
        context.saveGState()
        shadow(isDark ? 0.5 : 0.17, blur: 0.13, down: 0.055, in: context, scale)
        context.addPath(body)
        context.setFillColor(.gray(0, 1))
        context.fillPath()
        context.restoreGState()
        if glass.isOnPaper {
            // The light that it gathers falls into that shadow, just below it.
            context.shine(at: CGPoint(x: r * 0.1, y: r * 1.06), r * 0.42, [(0, isDark ? 0.07 : 0.4), (1, 0)])
        }
        context.restoreGState()

        context.saveGState()
        context.addPath(body)
        context.clip()
        // On paper it is clear, a little lighter than what it lies on. Over a picture it is a veil.
        context.setFillColor(isDark ? (glass.isOnPaper ? .gray(1, 0.045) : .gray(0, 0.5)) : .gray(1, glass.isOnPaper ? 0.55 : 0.56))
        context.fill(all)
        context.setFillColor(glass.accent.copy(alpha: isDark ? 0.1 : 0.08)!)
        context.fill(all)
        // A drop of water is a little darker where the light comes in, and bright where it leaves.
        context.drawLinearGradient(
            .shades(of: 0, [(0, isDark ? 0.1 : 0.06), (1, 0)]), start: CGPoint(x: -r * 0.4, y: -r),
            end: CGPoint(x: r * 0.2, y: r * 0.2), options: .drawsBeforeStartLocation
        )
        context.drawRadialGradient(
            .shades(of: 1, [(0, isDark ? 0.17 : 0.55), (0.55, isDark ? 0.05 : 0.18), (1, 0)]),
            startCenter: CGPoint(x: r * 0.3, y: r * 0.62), startRadius: 0,
            endCenter: CGPoint(x: r * 0.22, y: r * 0.46), endRadius: r * 0.9, options: []
        )
        // How thick the glass is: a soft line just inside the edge.
        context.addPath(body)
        context.setLineWidth(0.09 * size)
        context.setStrokeColor(isDark ? .gray(1, 0.07) : CGColor(red: 0.16, green: 0.12, blue: 0.08, alpha: 0.07))
        context.strokePath()
        // The lamp, mirrored at its upper left.
        context.translateBy(x: -r * 0.46, y: -r * 0.6)
        context.rotate(by: -38 * .pi / 180)
        context.scaleBy(x: 1, y: 0.3)
        context.shine(at: .zero, r * 0.36, [(0, isDark ? 0.42 : 0.9), (0.55, isDark ? 0.12 : 0.34), (1, 0)])
        context.restoreGState()

        // The rim: bright where the light comes from and where it leaves, dim between. Clockwise from the right.
        context.saveGState()
        context.addPath(body)
        context.clip()
        context.addPath(body)
        context.setLineWidth(2 * 1.2)
        context.replacePathWithStrokedPath()
        context.clip()
        let bright = isDark ? 0.7 : 1, dim = isDark ? 0.1 : 0.5, between = isDark ? 0.4 : 0.85, seam = (dim + between) / 2
        CGContextDrawConicGradient(
            context, .shades(of: 1, [(0, seam), (0.125, between), (0.375, dim), (0.625, bright), (0.875, dim), (1, seam)]), .zero, 0
        )
        context.restoreGState()
        if !isDark {
            // On light paper the glass also needs a hairline to end on.
            context.addPath(body)
            context.setLineWidth(0.5)
            context.setStrokeColor(CGColor(red: 0.24, green: 0.2, blue: 0.16, alpha: 0.2))
            context.strokePath()
        }
    }

    func drawEyes(_ glass: Glass, in context: CGContext, scale: Double, hasShadow: Bool) {
        if hasShadow { shadow(glass.isDark ? 0.4 : 0.2, blur: 0.035, down: 0.014, in: context, scale) }
        context.addPath(eyes)
        context.setFillColor(glass.ink)
        context.fillPath()
    }

    private func shadow(_ strength: Double, blur: Double, down: Double, in context: CGContext, _ scale: Double) {
        // In pixels, and with y going up.
        context.setShadow(offset: CGSize(width: 0, height: -down * size * scale), blur: blur * size * scale, color: .gray(0, strength))
    }
}

private extension CGColor {
    static func gray(_ white: Double, _ alpha: Double) -> CGColor { CGColor(srgbRed: white, green: white, blue: white, alpha: alpha) }
}

private extension CGGradient {
    /// One gray in several strengths, each at its place from 0 to 1.
    static func shades(of white: Double, _ stops: [(at: Double, alpha: Double)]) -> CGGradient {
        CGGradient(
            colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: stops.map { CGColor.gray(white, $0.alpha) } as CFArray,
            locations: stops.map { CGFloat($0.at) }
        )!
    }
}

private extension CGContext {
    func shine(at middle: CGPoint, _ radius: Double, _ stops: [(at: Double, alpha: Double)]) {
        drawRadialGradient(.shades(of: 1, stops), startCenter: middle, startRadius: 0, endCenter: middle, endRadius: radius, options: [])
    }
}
