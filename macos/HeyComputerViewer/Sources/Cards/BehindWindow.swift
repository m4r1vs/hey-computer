import AppKit
import SwiftUI

/// Whatever is behind the window, blurred, and nothing of what is in it. The window server
/// draws it, so it is in step with every window that moves.
public struct BehindWindow: NSViewRepresentable {
    private let material: NSVisualEffectView.Material
    private let state: NSVisualEffectView.State

    public init(_ material: NSVisualEffectView.Material, state: NSVisualEffectView.State = .active) {
        self.material = material
        self.state = state
    }

    public func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = material
        view.blendingMode = .behindWindow
        view.state = state
        return view
    }

    public func updateNSView(_ view: NSVisualEffectView, context: Context) {}
}
