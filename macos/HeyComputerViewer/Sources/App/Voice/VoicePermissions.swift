import AppKit
import ApplicationServices
import SwiftUI
import ViewerCards
import ViewerShared

/// What the app says when macOS does not let it see the key or use the microphone.
///
/// It is no alert: that would take the keyboard from whoever is typing, and would stop the prompt and
/// the window, which work without either of the two.
@MainActor
final class VoicePermissions {
    enum Kind: Equatable {
        /// To see the key while another app is in front.
        case key
        case microphone

        /// Where in System Settings it is given.
        var pane: URL {
            let name = self == .key ? "Privacy_Accessibility" : "Privacy_Microphone"
            return URL(string: "x-apple.systempreferences:com.apple.preference.security?\(name)")!
        }
    }

    private var panel: NSPanel?

    func explain(_ kind: Kind, copy: SharedCopy, accent: Color, notNow: @escaping () -> Void) {
        panel?.close()
        let note = PermissionNote(kind: kind, copy: copy.voice, accent: accent) { [weak self] opensSettings in
            self?.panel?.close()
            self?.panel = nil
            if opensSettings { Self.openSettings(kind) } else { notNow() }
        }
        let panel = PromptPanel(title: copy.brand.app) { _ in false }
        panel.contentView = NoteHost(rootView: note)
        panel.setContentSize(panel.contentView?.fittingSize ?? .zero)
        if let room = NSScreen.main?.visibleFrame {
            panel.setFrameOrigin(NSPoint(x: room.midX - panel.frame.width / 2, y: room.maxY - room.height / 4 - panel.frame.height))
        }
        panel.orderFrontRegardless()
        self.panel = panel
    }

    static func openSettings(_ kind: Kind) {
        // This puts the app into the list, which otherwise does not have it. macOS shows a question of its own.
        if kind == .key { _ = AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary) }
        NSWorkspace.shared.open(kind.pane)
    }
}

/// The app is not in front, and its buttons work with the first click all the same.
private final class NoteHost: NSHostingView<PermissionNote> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

struct PermissionNote: View {
    let kind: VoicePermissions.Kind
    let copy: SharedCopy.Voice
    let accent: Color
    /// True for the settings.
    let close: (Bool) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(kind == .key ? copy.keyTitle : copy.microphoneTitle).font(.headline)
            Text(kind == .key ? copy.key : copy.microphone).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                Spacer()
                Button(copy.notNow) { close(false) }.quietButton()
                Button(copy.openSettings) { close(true) }.buttonStyle(.borderedProminent).prominentTint()
            }
            .padding(.top, 10)
        }
        .padding(20)
        .frame(width: 400)
        .background(AnswerSheet(surface: .answer))
        .themeColor(accent)
        // For the shadow of the glass.
        .padding(PromptView.margin)
    }
}
