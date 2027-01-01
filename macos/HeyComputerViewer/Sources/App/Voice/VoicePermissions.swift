import AppKit
import ApplicationServices
import ViewerShared
import ViewerVoice

/// The two permissions that talking to Computer needs, and what the app says when one is missing.
@MainActor
enum VoicePermissions {
    enum Kind: Equatable {
        /// To see the key while another app is in front.
        case key
        case microphone

        /// Where in System Settings it is given.
        var pane: URL {
            let name = self == .key ? "Privacy_Accessibility" : "Privacy_Microphone"
            return URL(string: "x-apple.systempreferences:com.apple.preference.security?\(name)")!
        }

        func text(_ copy: SharedCopy.Voice) -> (title: String, body: String) {
            self == .key ? (copy.keyTitle, copy.key) : (copy.microphoneTitle, copy.microphone)
        }
    }

    /// Says what is missing and offers to open the right pane.
    static func explain(_ kind: Kind, copy: SharedCopy) {
        let (title, body) = kind.text(copy.voice)
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = body
        alert.addButton(withTitle: copy.voice.openSettings)
        alert.addButton(withTitle: copy.voice.notNow)
        NSApp.activate()
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        // This puts the app into the list, which otherwise does not have it. macOS shows a question of its own.
        if kind == .key { _ = AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary) }
        NSWorkspace.shared.open(kind.pane)
    }
}
