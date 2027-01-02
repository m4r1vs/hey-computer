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
    private(set) var drop = Drop()
    private weak var wave: WaveView?
    private weak var face: SeatView?
    /// In front of the glass, for a face that is not on its seat.
    private weak var front: FrontView?
    private var waveDrawn = -1.0, wallsMoved = -1.0, time = 0.0

    /// Where the glass is on its way between the menu bar and the composer.
    public let way = Way()

    /// How loud the voice is, from 0 to 1, for as long as it listens.
    public var level: () -> Double = { 0 }

    /// How far the sheet on which the face sits begins below the upper edge of the page, and how far the composer
    /// does. Without a page the face sits on the composer.
    public var sheetTop: CGFloat? { didSet { if sheetTop != oldValue { moveLine() } } }
    public var pageHeight: CGFloat? { didSet { if pageHeight != oldValue { moveLine() } } }

    fileprivate let walls = Walls()

    public init() {}

    public func show(_ state: WaveBar.State) {
        // Without motion no time passes, and it has another look all the same.
        waveDrawn = -1
        change { $0.show(state) }
    }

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

    /// `what` must not ask for `bar`, or Swift ends the app.
    fileprivate func change(_ what: (inout WaveBar) -> Void) {
        what(&bar)
        clock?.schedule()
        draw()
    }

    // MARK: The way from the menu bar and back

    /// The middle of the face in the menu bar, the lower edge of that, and the composer without an answer: points
    /// in the window.
    public func setPlaces(icon: CGPoint, roof: Double, field: CGRect) {
        guard drop.icon != icon || drop.roof != roof || drop.field != field else { return }
        (drop.icon, drop.roof, drop.field) = (icon, roof, field)
        draw()
    }

    /// Something of it is between the menu bar and the composer.

    /// A drop comes out of the menu bar, with the face in it.
    public func comeOut() { move { $0.comeOut() } }

    /// How large the words in the drop are. Nothing if there are none.
    public func hold(_ words: CGSize) {
        if words.width > 0 { bar.hear() }
        move { $0.hold(words) }
    }

    /// It becomes the composer, and the face jumps to its seat.
    public func becomeField(isQuick: Bool) {
        move { $0.becomeField(isQuick: isQuick) }
        if !drop.hasFace { change { $0.land() } }
    }

    /// The composer goes back into the menu bar, which takes `closes` seconds at most.
    public func close(hasAnswer: Bool) { move { $0.close(hasAnswer: hasAnswer) } }

    /// The drop goes back, which takes `leaves` seconds.
    public func leave(sulks: Bool = false) {
        if sulks { bar.sulk() }
        move { $0.leave() }
    }

    public static let lands = Drop.lands, leaves = Drop.leaves, closes = Drop.closes

    private func move(_ what: (inout Drop) -> Void) {
        drop.isStill = bar.isStill
        what(&drop)
        clock?.schedule()
        draw()
    }

    private func stepDrop(_ seconds: Double) {
        guard drop.isMoving || drop.isHeld else { return }
        drop.level = bar.state == .listening ? bar.heard : 0
        switch drop.step(seconds) {
        case .lands: bar.land()
        case .packs: drop.take(from: bar.placeInSight.map { CGPoint(x: $0.x + drop.field.minX, y: $0.y + drop.field.minY) })
        case nil: break
        }
    }

    // MARK: Time

    private var clock: PictureClock?

    fileprivate func attach(_ wave: WaveView) {
        clock?.follow(nil)
        self.wave = wave
        let clock = PictureClock(view: wave) { [weak self] in
            guard let self else { return .infinity }
            return drop.isMoving ? 0 : bar.pace
        } advance: { [weak self] in self?.advance($0) }
        self.clock = clock
        clock.follow(wave.window)
        bar.size = wave.bounds.size
        change { $0.hasKeyboard = wave.window?.isKeyWindow == true }
    }

    fileprivate func detach(_ wave: WaveView) {
        guard self.wave === wave else { return }
        clock?.follow(nil)
        clock = nil
    }

    fileprivate func attach(_ face: SeatView) {
        self.face = face
        draw()
    }

    fileprivate func attach(_ front: FrontView) {
        self.front = front
        draw()
    }

    func advance(_ seconds: Double) {
        if bar.state == .listening { bar.loudness = level() }
        stepDrop(seconds)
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
        if drop.hasFace {
            var place = drop.face()
            (place.x, place.y) = (place.x - drop.field.minX, place.y - drop.field.minY)
            bar.carry(place)
        }
        way.show(drop)
        wave?.clip(to: way.body)
        let isDue = waveDrawn < 0 || time - waveDrawn > (bar.isLively ? 0.012 : 0.09)
        if isDue, let wave, wave.window != nil {
            waveDrawn = time
            wave.show(bar.ribbon)
        }
        if let face { face.show(bar, in: drop.hasFace && !drop.isBehind ? front : nil) }
        let (left, right) = drop.isField ? bar.given : (0, 0)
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

// MARK: - Way

/// The glass of a composer that comes out of the menu bar, seen from the upper left corner of the composer.
@MainActor @Observable
public final class Way {
    /// Nil is all of the composer.
    private(set) var body: Drop.Body?
    private(set) var root: CGRect?
    public private(set) var part = 1.0
    fileprivate var field = CGSize.zero

    fileprivate func show(_ drop: Drop) {
        let corner = drop.field.origin
        var body = drop.body
        body?.rect.origin.x -= corner.x
        body?.rect.origin.y -= corner.y
        let size = drop.root
        let root = size < 0.01 ? nil : CGRect(x: drop.icon.x - corner.x, y: drop.icon.y - corner.y, width: 0, height: 0)
            .insetBy(dx: -15 * size, dy: -12 * size)
        if body != self.body { self.body = body }
        if root != self.root { self.root = root }
        if part != drop.part { part = drop.part }
        if field != drop.field.size { field = drop.field.size }
    }

    /// The outline of the glass.
    public var shape: WayShape { WayShape(piece: body) }
    /// That of what it hangs on to in the menu bar.
    public var rootShape: WayShape? { root.map { WayShape(piece: .init(rect: $0, radius: $0.height / 2)) } }

    /// How far what is in the composer has to move to stay in the middle of the glass, and how far its walls are in.
    private var shift: (x: Double, y: Double, cut: Double) {
        guard let body else { return (0, 0, 0) }
        return (body.rect.midX - field.width / 2, body.rect.midY - field.height / 2, max(0, (field.width - body.rect.width) / 2))
    }

    /// For what is at the left or the right edge of the composer: how far it moves, and how large it is.
    public func place(atLeft: Bool) -> (offset: CGSize, scale: Double) {
        let (x, y, cut) = shift
        return (CGSize(width: x + (atLeft ? cut : -cut), height: y), body == nil ? 1 : smoothstep(0.3, 0.9, part))
    }

    /// As it is now, for the effects of SwiftUI, which are not on the main thread.
    public var snapshot: WayNow { WayNow(body: body, part: part) }

    /// The size of words in the drop that have this one in the composer.
    public static func inDrop(_ size: CGSize, font: Double) -> CGSize {
        CGSize(width: size.width * Drop.words.size / font, height: size.height * Drop.words.size / font)
    }
}

public struct WayNow: Sendable {
    let body: Drop.Body?
    let part: Double

    /// For the words, which are small in the drop. `frame` is where they are in the composer.
    public func placeOfWords(_ frame: CGRect, font: Double) -> (offset: CGSize, scale: Double) {
        guard let body else { return (.zero, 1) }
        let small = Drop.words.size / font, scale = mix(small, 1, part)
        return (
            CGSize(
                width: body.rect.minX + mix(Drop.words.left, frame.minX, part) - frame.minX,
                height: body.rect.minY + mix((body.rect.height - frame.height * small) / 2, frame.minY, part) - frame.minY
            ), scale
        )
    }
}

extension WayNow {
    /// How much of a line of words is in the drop, which is not as wide as the newest ones at once.
    public func roomForWords(font: Double) -> Double? {
        body.map { max(0, ($0.rect.width - mix(Drop.words.left, 0, part) - 10) / mix(Drop.words.size / font, 1, part)) }
    }
}

/// A piece of glass anywhere, or the composer.
public struct WayShape: InsettableShape {
    let piece: Drop.Body?
    private var inset = 0.0

    init(piece: Drop.Body?) { self.piece = piece }

    public func path(in rect: CGRect) -> Path {
        let radius = piece?.radius ?? Drop.corner
        return Path(roundedRect: (piece?.rect ?? rect).insetBy(dx: inset, dy: inset), cornerRadius: max(0, radius - inset), style: .continuous)
    }

    public func inset(by amount: CGFloat) -> WayShape {
        var shape = self
        shape.inset += amount
        return shape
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
        if stage.bar.isStill != isStill {
            stage.change { $0.isStill = isStill }
            stage.redraw()
        }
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
    /// The glass that it is in. What is in there has its places in the whole composer.
    private let pane = CALayer()

    init(_ stage: ComposerStage) {
        self.stage = stage
        super.init(frame: .zero)
        wantsLayer = true
        // The outline of the composer, a little inside its border. Nothing of the wave shows beside it.
        pane.cornerRadius = Drop.corner - 1
        pane.cornerCurve = .continuous
        pane.masksToBounds = true
        layer?.addSublayer(pane)
        light.contentsGravity = .resize
        lens?.layers.forEach { pane.addSublayer($0) }
        pane.addSublayer(light)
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
        let center = NotificationCenter.default
        center.removeObserver(self)
        guard let window else { return stage.detach(self) }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            center.addObserver(self, selector: #selector(keyboardMoved(_:)), name: name, object: window)
        }
        stage.attach(self)
    }

    @objc private func keyboardMoved(_ notification: Notification) {
        stage.change { $0.hasKeyboard = notification.name == NSWindow.didBecomeKeyNotification }
    }

    func clip(to body: Drop.Body?) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        // It is a little inside of the composer, and y goes up here.
        let rect = (body?.rect.insetBy(dx: 1, dy: 1)).map { CGRect(x: $0.minX - 1, y: bounds.height + 1 - $0.maxY, width: $0.width, height: $0.height) } ?? bounds
        pane.isHidden = rect.isNull || rect.isEmpty || stage.drop.part < 0.02
        guard !pane.isHidden else { return }
        pane.cornerRadius = max(0, (body?.radius ?? Drop.corner) - 1)
        pane.frame = rect
        pane.bounds = CGRect(origin: rect.origin, size: rect.size)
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
    let bead = Bead(size: WaveBar.face.size)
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
        // It looks at the pointer wherever that is in the window, while that has the keyboard.
        let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        view.addTrackingArea(area)
        tracking = (area, view)
        stage.attach(self)
    }

    /// The places of the bar count from its upper left corner, and y goes down.
    private func place(_ point: CGPoint) -> CGPoint { CGPoint(x: point.x, y: stage.bar.size.height - point.y) }
    func place(ofWindow point: CGPoint) -> CGPoint { place(convert(point, from: nil)) }

    /// `front` has the face instead while that is in front of the glass.
    func show(_ bar: WaveBar, in front: NSView? = nil) {
        guard let window, let layer = (front ?? self).layer else { return }
        if bead.layer.superlayer !== layer { layer.addSublayer(bead.layer) }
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
    override public func mouseDown(with event: NSEvent) {
        let place = place(ofWindow: event.locationInWindow)
        stage.change { _ = $0.press(at: place) }
    }
    override public func mouseUp(with _: NSEvent) { stage.change { $0.release() } }
    private func point(_ event: NSEvent) {
        let place = place(ofWindow: event.locationInWindow)
        stage.change { $0.point(at: place) }
    }
}

/// Where the face is while it is not on its seat: in front of the composer, whose size this has.
public struct ComposerFront: NSViewRepresentable {
    let stage: ComposerStage

    public init(_ stage: ComposerStage) { self.stage = stage }
    public func makeNSView(context: Context) -> FrontView { FrontView(stage) }
    public func updateNSView(_: FrontView, context: Context) {}
    public func sizeThatFits(_ proposal: ProposedViewSize, nsView _: FrontView, context _: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }
}

public final class FrontView: NSView {
    private let stage: ComposerStage

    init(_ stage: ComposerStage) {
        self.stage = stage
        super.init(frame: .zero)
        wantsLayer = true
        setAccessibilityElement(false)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("init(coder:) is not supported") }

    override public func hitTest(_: NSPoint) -> NSView? { nil }

    override public func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { stage.attach(self) }
    }
}
