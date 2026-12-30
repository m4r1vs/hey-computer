import AppKit
import SwiftUI

extension EnvironmentValues {
    /// Of a block that is higher than its frame may be.
    @Entry var heightLimit: HeightLimit?
}

/// What there is to see of a block.
struct HeightLimit: Equatable {
    var height: CGFloat
    var from: CGFloat
}

/// A piece that SwiftUI draws, with the contract of `CardHostView`: the owner gives
/// the frame, and changes its height when `onHeight` says so.
@MainActor
final class HostedBlock: NSView {
    @MainActor @Observable
    final class Model {
        var content = AnyView(EmptyView())
        var limit: HeightLimit?
        @ObservationIgnored var onHeight: ((CGFloat) -> Void)?
    }

    private struct Root: View {
        let model: Model

        var body: some View {
            model.content
                .environment(\.heightLimit, model.limit)
                .fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { model.onHeight?($0.rounded(.up)) }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
    }

    var onHeight: ((CGFloat) -> Void)?
    /// All that there is of it for now. Its own height stays what it was.
    var limit: HeightLimit? {
        didSet { if limit != oldValue { model.limit = limit } }
    }
    /// How much of it can be clicked on, from its right edge, if not all.
    var hitWidth: CGFloat?

    private var told: CGFloat?
    private let model = Model()
    private let host: NSHostingView<Root>

    init() {
        host = NSHostingView(rootView: Root(model: model))
        host.sizingOptions = []
        host.safeAreaRegions = []
        super.init(frame: .zero)
        addSubview(host)
        model.onHeight = { [weak self] height in
            guard let self, self.bounds.width > 0, self.limit == nil else { return }
            // As in `CardHostView`.
            guard abs(height - self.bounds.height) > 0.01 || abs(height - (self.told ?? height)) > 0.01 else { return }
            self.told = height
            self.onHeight?(height)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("never in a nib") }

    override var isFlipped: Bool { true }

    override func hitTest(_ point: NSPoint) -> NSView? {
        if let hitWidth, let superview, convert(point, from: superview).x < bounds.maxX - hitWidth { return nil }
        return super.hitTest(point)
    }

    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        host.frame = bounds
    }

    func show(_ content: AnyView) {
        model.content = content
    }

    /// Controls are higher outside of a window than in one.
    private static let measure = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)

    /// What the content takes, laid out in a window that is never shown.
    func height(forWidth width: CGFloat) -> CGFloat {
        let host = NSHostingView(rootView: model.content.fixedSize(horizontal: false, vertical: true).frame(width: width))
        host.safeAreaRegions = []
        Self.measure.contentView = host
        defer { Self.measure.contentView = nil }
        host.layoutSubtreeIfNeeded()
        return host.fittingSize.height.rounded(.up)
    }
}
