import SwiftUI
import ViewerShared

/// The small drawings: a few round shapes in their own colors, each layer lit from above. The
/// cloud is frosted, so the sun behind it shines through. All on a grid of 32, made of circles,
/// capsules and one path each, so that the other hosts can have the very same.
struct SkyIcon: View {
    @Environment(\.colorScheme) private var scheme
    let sky: Sky
    var size: CGFloat = 34

    var body: some View {
        Canvas { context, room in
            context.scaleBy(x: room.width / 32, y: room.height / 32)
            Drawing(sky: sky, isDark: scheme == .dark).draw(in: &context)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

private struct Drawing {
    let sky: Sky
    let isDark: Bool

    private enum Paint {
        static let sun = [Color(hex: 0xFFDF5C), Color(hex: 0xFFA319)]
        static let ray = [Color(hex: 0xFFC93C), Color(hex: 0xFF9A1F)]
        static let moon = [Color(hex: 0xFFF0B8), Color(hex: 0xF3BE4B)]
        static let cloud = [Color(hex: 0xF7FAFE), Color(hex: 0xA9BFDA)]
        static let gray = [Color(hex: 0xD3DEEB), Color(hex: 0x7E94B2)]
        static let dark = [Color(hex: 0xA3B2C9), Color(hex: 0x566A8A)]
        static let water = [Color(hex: 0x6CC0FF), Color(hex: 0x1F7DF1)]
        static let shadedIce = [Color(hex: 0x6DB6F0), Color(hex: 0x2F86D6)]
        static let ice = [Color(hex: 0xD8F0FF), Color(hex: 0x74BFF5)]
        static let bolt = [Color(hex: 0xFFE45C), Color(hex: 0xFFB000)]
        static let air = [Color(hex: 0x9ED8F2), Color(hex: 0x4F9FD6)]
        static let mist = [Color(hex: 0xC3D1E1), Color(hex: 0x91A6BF)]
    }

    func draw(in context: inout GraphicsContext) {
        switch sky {
        case .sun: sun(&context, at: CGPoint(x: 16, y: 16), radius: 7)
        case .night:
            moon(&context, at: CGPoint(x: 15, y: 16.5), radius: 10)
            star(&context, at: CGPoint(x: 25, y: 8.2), 2.9)
            star(&context, at: CGPoint(x: 27.6, y: 16), 1.8)
        case .partly:
            sun(&context, at: CGPoint(x: 20.2, y: 11.4), radius: 5.6)
            cloud(&context, Paint.cloud, at: CGPoint(x: 2.5, y: 11.5), scale: 1, glow: (Paint.sun, CGPoint(x: 20.2, y: 12)))
        case .partlyNight:
            moon(&context, at: CGPoint(x: 20.4, y: 11.4), radius: 7.6)
            cloud(&context, Paint.gray, at: CGPoint(x: 2.5, y: 11.5), scale: 1, glow: (Paint.moon, CGPoint(x: 20, y: 13)))
        case .cloud:
            cloud(&context, Paint.gray, at: CGPoint(x: 12.4, y: 5.6), scale: 0.72)
            cloud(&context, Paint.cloud, at: CGPoint(x: 2, y: 9.4), scale: 1.02, glow: (Paint.gray, CGPoint(x: 22, y: 12)))
        case .drizzle:
            cloud(&context, Paint.cloud, at: CGPoint(x: 3.4, y: 3.6), scale: 1)
            drops(&context, [(11, 23.4, 2.6), (17, 23.4, 2.6), (22.6, 23.4, 2.6), (13.4, 28, 1.6), (19.4, 28, 1.6)])
        case .rain:
            cloud(&context, Paint.gray, at: CGPoint(x: 3.4, y: 3.2), scale: 1)
            drops(&context, [(10.4, 23.2, 5), (16.4, 23.2, 7.2), (22.4, 23.2, 5)])
        case .downpour:
            cloud(&context, Paint.dark, at: CGPoint(x: 3.4, y: 2.4), scale: 1)
            drops(&context, [(8.6, 22.4, 5.4), (13.6, 22.4, 8.6), (18.6, 22.4, 8.6), (23.6, 22.4, 5.4)])
        case .sleet:
            cloud(&context, Paint.gray, at: CGPoint(x: 3.4, y: 3), scale: 1)
            drops(&context, [(11, 23.2, 5.4), (22.4, 23.2, 5.4)])
            flake(&context, at: CGPoint(x: 16, y: 27), 2.8)
        case .snow:
            cloud(&context, Paint.cloud, at: CGPoint(x: 3.4, y: 2.4), scale: 1)
            flake(&context, at: CGPoint(x: 9.6, y: 24.6), 2.7)
            flake(&context, at: CGPoint(x: 16.4, y: 27.4), 3.1)
            flake(&context, at: CGPoint(x: 23, y: 24.2), 2.4)
        case .thunder:
            cloud(&context, Paint.dark, at: CGPoint(x: 3.4, y: 2.4), scale: 1)
            drops(&context, [(9.4, 22.8, 4.6), (23.4, 22.8, 4.6)])
            bolt(&context)
        case .fog:
            cloud(&context, Paint.cloud, at: CGPoint(x: 3.4, y: 2.6), scale: 0.98)
            for (x, y, length) in [(6.0, 23.4, 14.5), (22.8, 23.4, 3.6), (9.0, 27.6, 3.0), (14.4, 27.6, 11.6)] {
                fill(&context, Path(roundedRect: CGRect(x: x, y: y - 1.15, width: length, height: 2.3), cornerRadius: 1.15), Paint.mist)
            }
        case .wind: wind(&context)
        }
    }

    private func fill(_ context: inout GraphicsContext, _ path: Path, _ colors: [Color]) {
        let box = path.boundingRect
        context.fill(path, with: .linearGradient(
            Gradient(colors: colors), startPoint: CGPoint(x: box.midX, y: box.minY), endPoint: CGPoint(x: box.midX, y: box.maxY)
        ))
    }

    private func sun(_ context: inout GraphicsContext, at center: CGPoint, radius: CGFloat) {
        var rays = Path()
        for step in 0..<8 {
            let angle = (Double(step) + 0.5) * .pi / 4
            let from = radius + radius * 0.42, to = radius + radius * 0.86
            rays.move(to: CGPoint(x: center.x + cos(angle) * from, y: center.y + sin(angle) * from))
            rays.addLine(to: CGPoint(x: center.x + cos(angle) * to, y: center.y + sin(angle) * to))
        }
        fill(&context, rays.strokedPath(StrokeStyle(lineWidth: radius * 0.36, lineCap: .round)), Paint.ray)
        fill(&context, Path(ellipseIn: CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2)), Paint.sun)
    }

    private func moon(_ context: inout GraphicsContext, at center: CGPoint, radius: CGFloat) {
        let whole = Path(ellipseIn: CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2))
        let bite = Path(ellipseIn: CGRect(x: center.x - radius * 0.32, y: center.y - radius * 1.32, width: radius * 1.76, height: radius * 1.76))
        fill(&context, whole.subtracting(bite), Paint.moon)
    }

    private func star(_ context: inout GraphicsContext, at center: CGPoint, _ size: CGFloat) {
        var path = Path()
        for step in 0..<4 {
            let angle = Double(step) * .pi / 2 - .pi / 2
            let point = CGPoint(x: center.x + cos(angle) * size, y: center.y + sin(angle) * size)
            step == 0 ? path.move(to: point) : path.addQuadCurve(to: point, control: center)
        }
        path.addQuadCurve(to: CGPoint(x: center.x, y: center.y - size), control: center)
        fill(&context, path, Paint.moon)
    }

    /// 25 wide and 17 high at a scale of 1.
    private static let cloudShape: Path = {
        var path = Path(roundedRect: CGRect(x: 0, y: 7.6, width: 25, height: 9.8), cornerRadius: 4.9)
        path = path.union(Path(ellipseIn: CGRect(x: 4.2, y: 0.4, width: 12.6, height: 12.6)))
        return path.union(Path(ellipseIn: CGRect(x: 13.2, y: 4, width: 9.2, height: 9.2)))
    }()

    private func cloud(
        _ context: inout GraphicsContext, _ colors: [Color], at origin: CGPoint, scale: CGFloat, glow: ([Color], CGPoint)? = nil
    ) {
        let path = Self.cloudShape.applying(CGAffineTransform(translationX: origin.x, y: origin.y).scaledBy(x: scale, y: scale))
        fill(&context, path, colors)
        if let (colors, center) = glow {
            context.drawLayer { layer in
                layer.clip(to: path)
                layer.addFilter(.blur(radius: 2.6))
                layer.opacity = 0.6
                layer.fill(Path(ellipseIn: CGRect(x: center.x - 5.2, y: center.y - 5.2, width: 10.4, height: 10.4)), with: .color(colors[1]))
            }
        }
        // The rim that catches the light.
        context.drawLayer { layer in
            layer.clip(to: path)
            layer.stroke(path, with: .linearGradient(
                Gradient(colors: [.white.opacity(0.95), .white.opacity(0)]),
                startPoint: CGPoint(x: 0, y: path.boundingRect.minY), endPoint: CGPoint(x: 0, y: path.boundingRect.midY)
            ), lineWidth: 1.5)
        }
    }

    /// From the top, slanted as the wind has it.
    private func drops(_ context: inout GraphicsContext, _ drops: [(CGFloat, CGFloat, CGFloat)]) {
        for (x, y, length) in drops {
            var path = Path()
            path.move(to: CGPoint(x: x, y: y))
            path.addLine(to: CGPoint(x: x - length * 0.32, y: y + length * 0.94))
            fill(&context, path.strokedPath(StrokeStyle(lineWidth: 2.3, lineCap: .round)), Paint.water)
        }
    }

    private func flake(_ context: inout GraphicsContext, at center: CGPoint, _ size: CGFloat) {
        var path = Path()
        for step in 0..<3 {
            let angle = Double(step) * .pi / 3 + .pi / 6
            path.move(to: CGPoint(x: center.x - cos(angle) * size, y: center.y - sin(angle) * size))
            path.addLine(to: CGPoint(x: center.x + cos(angle) * size, y: center.y + sin(angle) * size))
        }
        fill(&context, path.strokedPath(StrokeStyle(lineWidth: 1.6, lineCap: .round)), isDark ? Paint.ice : Paint.shadedIce)
    }

    private func bolt(_ context: inout GraphicsContext) {
        var path = Path()
        path.addLines([
            CGPoint(x: 18.6, y: 15.4), CGPoint(x: 11.6, y: 23.8), CGPoint(x: 15.6, y: 23.8), CGPoint(x: 13.6, y: 30.4),
            CGPoint(x: 21.2, y: 21.4), CGPoint(x: 17, y: 21.4),
        ])
        path.closeSubpath()
        let round = path.union(path.strokedPath(StrokeStyle(lineWidth: 1.3, lineJoin: .round)))
        fill(&context, round, Paint.bolt)
    }

    private func wind(_ context: inout GraphicsContext) {
        var path = Path()
        path.move(to: CGPoint(x: 3.4, y: 12.6))
        path.addLine(to: CGPoint(x: 17.4, y: 12.6))
        path.addArc(center: CGPoint(x: 17.4, y: 8.8), radius: 3.8, startAngle: .degrees(90), endAngle: .degrees(-165), clockwise: true)
        path.move(to: CGPoint(x: 6.4, y: 17.4))
        path.addLine(to: CGPoint(x: 24.2, y: 17.4))
        path.addArc(center: CGPoint(x: 24.2, y: 13.4), radius: 4, startAngle: .degrees(90), endAngle: .degrees(-150), clockwise: true)
        path.move(to: CGPoint(x: 3.4, y: 22.2))
        path.addLine(to: CGPoint(x: 15.8, y: 22.2))
        path.addArc(center: CGPoint(x: 15.8, y: 25.4), radius: 3.2, startAngle: .degrees(-90), endAngle: .degrees(150), clockwise: false)
        fill(&context, path.strokedPath(StrokeStyle(lineWidth: 2.5, lineCap: .round)), Paint.air)
    }
}

extension Color {
    init(hex: Int) {
        self.init(red: Double(hex >> 16 & 0xFF) / 255, green: Double(hex >> 8 & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }
}
