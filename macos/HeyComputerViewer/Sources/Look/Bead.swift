import AppKit

/// The face as a layer whose y goes up. Its body and its eyes are two pictures, each of which is drawn again only
/// when it has changed: a face at rest blinks and looks around, and its body does no more than lean.
@MainActor
final class Bead {
    /// So much larger than the face its picture is, for the shadow.
    private static let room = 1.5

    let layer = CALayer()
    private let size: Double
    private let lens = Lens("face", [.bend])
    private let trunk = CALayer(), front = CALayer()
    private var drawn: (body: CGPath, eyes: CGPath, ink: CGColor, scale: Double)?
    var isBarDark = false
    var glass = FacePicture.Glass(isDark: false, accent: .black, isOnPaper: true) { didSet { if glass != oldValue { drawn = nil } } }

    init(size: Double) {
        self.size = size
        layer.bounds = CGRect(x: 0, y: 0, width: size * Self.room, height: size * Self.room)
        // The picture of the body lies on the lens.
        let body = CALayer()
        for part in [trunk, front, body] { part.frame = layer.bounds }
        for part in (lens?.layers ?? []) + [body] { trunk.addSublayer(part) }
        layer.addSublayer(trunk)
        layer.addSublayer(front)
    }

    func show(_ face: Face, _ place: WaveBar.Place, in window: NSWindow) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        layer.isHidden = place.nearness <= 0.001
        guard !layer.isHidden else { return }
        layer.position = CGPoint(x: place.x, y: place.y)
        // Turned and stretched in the picture: a layer that is turned itself bends nothing.
        let form = CGAffineTransform(rotationAngle: place.angle * .pi / 180)
            .scaledBy(x: place.wide * place.nearness, y: place.high * place.nearness)
        let now = FacePicture(face, size: size, form, trunk: max(0.01, place.trunk)), scale = window.backingScaleFactor
        trunk.position = CGPoint(x: layer.bounds.midX + now.middle.x, y: layer.bounds.midY - now.middle.y)
        trunk.isHidden = place.trunk <= 0.01
        if !trunk.isHidden, drawn?.body != now.body || drawn?.scale != scale {
            trunk.sublayers?.last?.contents = picture(scale) { now.drawBody(glass, in: $0, scale: scale) }
            lens?.show(map(now, window.screen?.colorSpace?.cgColorSpace ?? CGColorSpaceCreateDeviceRGB()), in: trunk.bounds)
        }
        let ink = glass.ink(place.barInk, isBarDark: isBarDark)
        if drawn?.eyes != now.eyes || drawn?.ink != ink || drawn?.scale != scale {
            front.contents = picture(scale) { now.drawEyes(glass, ink, in: $0, scale: scale, hasShadow: !trunk.isHidden) }
        }
        drawn = (trunk.isHidden ? CGMutablePath() : now.body, now.eyes, ink, Double(scale))
    }

    /// Its middle is its origin, its unit is a point, and its y goes down.
    private func context(_ scale: Double) -> CGContext? {
        let pixels = Int((size * Self.room * scale).rounded(.up))
        let context = CGContext(
            data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: pixels * 4,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        )
        context?.translateBy(x: Double(pixels) / 2, y: Double(pixels) / 2)
        context?.scaleBy(x: scale, y: -scale)
        return context
    }

    private func picture(_ scale: Double, _ draw: (CGContext) -> Void) -> CGImage? {
        guard let context = context(scale) else { return nil }
        draw(context)
        return context.makeImage()
    }

    /// A ball of glass: in the middle things are a little larger, and at the edge one sees what is beside it.
    private func map(_ now: FacePicture, _ colorSpace: CGColorSpace) -> CGImage? {
        guard let context = context(1) else { return nil }
        context.addPath(now.body)
        context.fillPath()
        guard let drawn = context.data?.assumingMemoryBound(to: UInt32.self) else { return nil }
        let count = context.width, half = Double(count) / 2, r = now.radius
        let pixels = (0..<count * count).map { index in
            let x = Double(index % count) + 0.5 - half, y = Double(index / count) + 0.5 - half
            let edge = max(0, hypot(x, y) / r - 0.5) / 0.5, from = -0.14 - 0.7 * min(1, edge * edge)
            return Lens.pixel(x: x * from, y: y * from, coverage: Double(drawn[index] >> 24) / 255)
        }
        return .of(pixels, columns: count, colorSpace: colorSpace)
    }
}

/// Only the eyes and brows, for a place where there is no view that could be drawn in, as the menu bar.
@MainActor
public final class SmallFace {
    private var face = Face(seed: 11)
    private let size: Double
    private let show: () -> Void
    private var isOn = false
    private var timer: Timer?
    private var last = 0.0

    /// Calls `show` for each new picture.
    public init(size: Double, show: @escaping () -> Void) {
        (self.size, self.show) = (size, show)
        face.size = size
        start()
    }

    public var mood: Mood {
        get { face.mood }
        set {
            guard newValue != face.mood else { return }
            face.mood = newValue
            if isOn { start() }
        }
    }

    /// Around its middle, with y going down.
    public var eyes: CGPath { FacePicture(face, size: size).eyes }

    public func start() {
        stop()
        face.isStill = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        (isOn, last) = (true, CACurrentMediaTime())
        plan()
    }

    public func stop() {
        timer?.invalidate()
        (isOn, timer) = (false, nil)
    }

    private func plan() {
        guard !face.isStill else { return }
        // Its outline, which nobody sees here, turns all the time.
        let pace = max(1 / 30, face.paceOfEyes)
        timer = .scheduledTimer(withTimeInterval: pace, repeats: false) { [weak self] _ in MainActor.assumeIsolated { self?.tick() } }
    }

    private func tick() {
        let now = CACurrentMediaTime(), passed = max(0, min(30, now - last))
        last = now
        face.advance(passed)
        show()
        plan()
    }
}
