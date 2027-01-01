import AppKit
import SwiftUI

/// The wave in a composer and the face that looks over its edge, which are two views with one clock: the face is
/// behind everything that lies above the composer, and the wave just behind its glass.
///
/// They move by their layers alone. A frame drawn by SwiftUI makes the window measure all of its content again,
/// which for something that never stops costs more than the wave itself.
@MainActor
public final class ComposerStage {
    private(set) var bar = WaveBar(seed: 5)
    private weak var wave: WaveView?
    private weak var face: SeatView?
    private var waveDrawn = -1.0, wallsMoved = -1.0, time = 0.0

    /// How loud the voice is, from 0 to 1, for as long as it listens.
    public var level: () -> Double = { 0 }

    /// How far the sheet on which the face sits begins below the upper edge of the page, and how far the composer
    /// does. Without a page the face sits on the composer.
    public var sheetTop: CGFloat? { didSet { if sheetTop != oldValue { moveLine() } } }
    public var pageHeight: CGFloat? { didSet { if pageHeight != oldValue { moveLine() } } }

    fileprivate let walls = Walls()

    public init() {}

    public func show(_ state: WaveBar.State) { change { $0.show(state) } }

    /// A step of the work.
    public func step() { change { $0.step() } }

    /// Where somebody writes, in the coordinates of the window.
    public func look(atCaret place: CGPoint?) {
        let place = place.flatMap { place in face.map { $0.place(ofWindow: place) } }
        change { $0.caret = place }
    }

    private func moveLine() {
        // While older answers are read, the newest can be below the page.
        let line = pageHeight.flatMap { height in sheetTop.map { max(0, height - $0) } } ?? 0
        // By less than this it is the reader who scrolls, or an answer that grows by a line.
        change { $0.setLine(line, glides: abs(line - $0.wantedLine) > 30) }
    }

    fileprivate func change(_ what: (inout WaveBar) -> Void) {
        what(&bar)
        clock?.schedule()
        draw()
    }

    // MARK: Time

    private var clock: PictureClock?

    fileprivate func attach(_ wave: WaveView) {
        self.wave = wave
        let clock = PictureClock(view: wave) { [weak self] in self?.bar.pace ?? .infinity } advance: { [weak self] in self?.advance($0) }
        self.clock = clock
        clock.follow(wave.window)
        bar.size = wave.bounds.size
        draw()
    }

    fileprivate func attach(_ face: SeatView) {
        self.face = face
        draw()
    }

    func advance(_ seconds: Double) {
        if bar.state == .listening { bar.loudness = level() }
        bar.advance(seconds)
        time += seconds
        draw()
    }

    fileprivate func resize() {
        guard let wave, wave.bounds.size != bar.size else { return }
        bar.size = wave.bounds.size
        waveDrawn = -1
        draw()
    }

    /// The face can need more pictures than the wave, whose drifting is slow.
    func draw() {
        let isDue = waveDrawn < 0 || time - waveDrawn > (bar.isLively ? 0.012 : 0.09) || bar.isStill
        if isDue, let wave, wave.window != nil {
            waveDrawn = time
            wave.show(bar.ribbon)
        }
        face?.show(bar)
        let (left, right) = bar.given
        // Not more often: each time SwiftUI draws the whole composer.
        if abs(left - walls.left) + abs(right - walls.right) >= 0.25, abs(time - wallsMoved) >= 0.05 {
            (walls.left, walls.right, wallsMoved) = (left, right, time)
        }
    }

    fileprivate func redraw() {
        waveDrawn = -1
        draw()
    }
}

// MARK: - Walls

/// How far the ends of the pane give way under the wave, in points.
@MainActor @Observable
private final class Walls {
    var left = 0.0
    var right = 0.0
}

public extension View {
    /// For the composer with its wave.
    func givesWay(to stage: ComposerStage) -> some View { modifier(GivesWay(walls: stage.walls)) }
}

private struct GivesWay: ViewModifier {
    let walls: Walls

    func body(content: Content) -> some View {
        let (left, right) = (walls.left, walls.right)
        content.visualEffect { view, space in
            view.scaleEffect(x: 1 + (left + right) / max(1, space.size.width)).offset(x: (right - left) / 2)
        }
    }
}

// MARK: - Wave

/// The wave of a composer, to be put behind its glass.
///
/// There are two pieces of glass. The wave is a lens of its own and bends whatever is behind the window; the
/// composer's glass, which is the system's, blurs and bends that once more. Glass also splits the light, red the
/// least and blue the most, and the system's does not. The lens does it to what is behind it, and `BentLight` to
/// the lamps of the room, which can be seen on an empty page too.
public struct ComposerWave: NSViewRepresentable {
    let stage: ComposerStage

    public init(_ stage: ComposerStage) { self.stage = stage }

    public func makeNSView(context: Context) -> WaveView {
        let view = WaveView(stage)
        updateNSView(view, context: context)
        return view
    }

    public func updateNSView(_ view: WaveView, context: Context) {
        view.isDark = context.environment.colorScheme == .dark
        let isStill = context.environment.accessibilityReduceMotion
        if stage.bar.isStill != isStill { stage.change { $0.isStill = isStill } }
    }

    public func sizeThatFits(_ proposal: ProposedViewSize, nsView _: WaveView, context _: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }
}

public final class WaveView: NSView {
    var isDark = false { didSet { if isDark != oldValue { stage.redraw() } } }

    private let stage: ComposerStage
    private let lens = Lens("wave", [.bend, .split])
    private let light = CALayer()

    init(_ stage: ComposerStage) {
        self.stage = stage
        super.init(frame: .zero)
        wantsLayer = true
        // The outline of the composer, a little inside its border. Nothing of the wave shows beside it.
        layer?.cornerRadius = 23
        layer?.cornerCurve = .continuous
        layer?.masksToBounds = true
        light.contentsGravity = .resize
        lens?.layers.forEach { layer?.addSublayer($0) }
        layer?.addSublayer(light)
        // The page says in words what the turn does.
        setAccessibilityElement(false)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("init(coder:) is not supported") }

    /// Clicks and scrolling belong to what is behind it.
    override public func hitTest(_: NSPoint) -> NSView? { nil }

    override public func layout() {
        super.layout()
        stage.resize()
    }

    override public func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { stage.attach(self) }
    }

    func show(_ ribbon: GlassRibbon) {
        guard bounds.width > 1, bounds.height > 1 else { return }
        let slices = ribbon.slices
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        light.frame = bounds
        light.contents = BentLight(ribbon: ribbon, isDark: isDark).image(slices)
        if let lens {
            // Clear glass at rest, when the second lens would only cost something.
            lens.layers[1].opacity = Float(ribbon.energy)
            lens.layers[1].isHidden = ribbon.energy < 0.004
            lens.show(ribbon.lens(slices, window?.screen?.colorSpace?.cgColorSpace ?? CGColorSpaceCreateDeviceRGB()), in: bounds)
        }
        CATransaction.commit()
    }
}

// MARK: - Face

/// The face of a composer. It goes behind all that stands on the composer, has the same lower edge as that, and
/// has `WaveBar.room` more above it.
public struct ComposerFace: NSViewRepresentable {
    let stage: ComposerStage
    let accent: Color
    /// It lies on a page, and not on whatever is behind the window.
    let isOnPaper: Bool

    public init(_ stage: ComposerStage, accent: Color, isOnPaper: Bool) {
        (self.stage, self.accent, self.isOnPaper) = (stage, accent, isOnPaper)
    }

    public func makeNSView(context: Context) -> SeatView {
        let view = SeatView(stage)
        updateNSView(view, context: context)
        return view
    }

    public func updateNSView(_ view: SeatView, context: Context) {
        view.bead.glass = .init(
            isDark: context.environment.colorScheme == .dark, accent: accent.resolve(in: context.environment).cgColor, isOnPaper: isOnPaper
        )
        view.show(stage.bar)
    }

    public func sizeThatFits(_ proposal: ProposedViewSize, nsView _: SeatView, context _: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }
}

public final class SeatView: NSView {
    let bead = Bead(size: WaveBar.face.size, hasBody: true)
    private let stage: ComposerStage
    private var tracking: (area: NSTrackingArea, view: NSView)?

    init(_ stage: ComposerStage) {
        self.stage = stage
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(bead.layer)
        setAccessibilityElement(false)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("init(coder:) is not supported") }

    override public func layout() {
        super.layout()
        show(stage.bar)
    }

    override public func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        tracking.map { $0.view.removeTrackingArea($0.area) }
        tracking = nil
        guard let view = window?.contentView else { return }
        // It looks at the pointer wherever that is in the window.
        let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self)
        view.addTrackingArea(area)
        tracking = (area, view)
        stage.attach(self)
    }

    /// The places of the bar count from its upper left corner, and y goes down.
    private func place(_ point: CGPoint) -> CGPoint { CGPoint(x: point.x, y: stage.bar.size.height - point.y) }
    func place(ofWindow point: CGPoint) -> CGPoint { place(convert(point, from: nil)) }

    func show(_ bar: WaveBar) {
        guard let window else { return }
        var at = bar.place
        at.y = bar.size.height - at.y
        bead.show(bar.face, at, in: window)
    }

    // MARK: Pointer

    override public func hitTest(_ point: NSPoint) -> NSView? { stage.bar.isOnFace(place(convert(point, from: superview))) ? self : nil }
    override public func acceptsFirstMouse(for _: NSEvent?) -> Bool { true }
    override public func mouseMoved(with event: NSEvent) { point(event) }
    override public func mouseDragged(with event: NSEvent) { point(event) }
    override public func mouseExited(with _: NSEvent) { stage.change { $0.point(at: nil) } }
    override public func mouseDown(with event: NSEvent) { stage.change { _ = $0.press(at: place(ofWindow: event.locationInWindow)) } }
    override public func mouseUp(with _: NSEvent) { stage.change { $0.release() } }
    private func point(_ event: NSEvent) { stage.change { $0.point(at: place(ofWindow: event.locationInWindow)) } }
}
