import AppKit
import SwiftUI

/// A piece that SwiftUI draws, with the contract of `CardHostView`: the owner gives
/// the frame, and changes its height when `onHeight` says so.
@MainActor
final class HostedBlock: NSView {
    @MainActor @Observable
    final class Model {
        var content = AnyView(EmptyView())
        @ObservationIgnored var onHeight: ((CGFloat) -> Void)?
    }

    private struct Root: View {
        let model: Model

        var body: some View {
            model.content
                .fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { model.onHeight?($0.rounded(.up)) }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
    }

    var onHeight: ((CGFloat) -> Void)?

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
            guard let self, self.bounds.width > 0 else { return }
            // As in `CardHostView`.
            guard abs(height - self.bounds.height) > 0.01 || abs(height - (self.told ?? height)) > 0.01 else { return }
            self.told = height
            self.onHeight?(height)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("never in a nib") }

    override var isFlipped: Bool { true }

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
