import AppKit
import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerMarkdown
import ViewerShared

/// The switch between the web canvas and the native view of a conversation. It is
/// off unless asked for:
///
/// ```sh
/// defaults write <bundle id of the app> nativeConversation -bool true
/// ```
///
/// or `HEY_COMPUTER_NATIVE_CONVERSATION=1`, or in the View menu.
///
/// With it, `ConversationModel` follows every event beside the web canvas, and alone
/// says when to attach to a conversation. The canvas stays loaded and up to date. It
/// is what is seen for everything that is no thread, and for a thread with anything
/// that the native view cannot show.
public enum NativeConversation {
    static let key = "nativeConversation"
    private static let variable = "HEY_COMPUTER_NATIVE_CONVERSATION"

    public static var isOn: Bool {
        ProcessInfo.processInfo.environment[variable].map { $0 == "1" } ?? UserDefaults.standard.bool(forKey: key)
    }

    private static let placeKey = "nativeConversationPlace"

    private struct SavedPlace: Codable {
        var opened: UInt64
        var place: ConversationView.ReadingPlace
    }

    /// Where the reader was in the thread that the window opens again by this turn. What the bridge
    /// keeps is a distance from the top, which means nothing before all heights are known.
    static func place(openedBy turn: UInt64) -> ConversationView.Place? {
        guard let data = UserDefaults.standard.data(forKey: placeKey),
              let saved = try? JSONDecoder().decode(SavedPlace.self, from: data), saved.opened == turn
        else { return nil }
        return .reading(saved.place)
    }

    static func save(_ place: ConversationView.ReadingPlace?, openedBy turn: UInt64?) {
        let data = turn.flatMap { turn in place.flatMap { try? JSONEncoder().encode(SavedPlace(opened: turn, place: $0)) } }
        UserDefaults.standard.set(data, forKey: placeKey)
    }

    static func forget() {
        UserDefaults.standard.removeObject(forKey: placeKey)
        UserDefaults.standard.removeObject(forKey: key)
    }

    /// For now and for every start after this one.
    static func choose(_ isOn: Bool) {
        // Or the menu would do nothing in an app that was started with it.
        unsetenv(variable)
        UserDefaults.standard.set(isOn, forKey: key)
    }

    /// What the bridge needs to know of it.
    static func environment(_ environment: [String: String]) -> [String: String] {
        guard isOn else { return environment }
        return environment.merging(["HEY_COMPUTER_VIEWER_SEGMENTS": "1"]) { $1 }
    }
}

extension AppState {
    func makeConversation() -> ConversationModel {
        let cards = CardContext(copy: copy.card, accent: Self.accent(of: themeManager.effectivePalette))
        let model = ConversationModel(
            assets: MarkdownAssets(
                file: { [weak self] name in
                    CanvasAssetResolver.resolveAsset(relativePath: name, bootAssetsDir: self?.bootFlags.assetsDir)
                        .flatMap { try? Data(contentsOf: $0) }
                },
                image: { [weak self] in await self?.localImage(at: $0) }
            ),
            look: pageLook, cards: cards, copy: copy
        )

        cards.send = { [weak self] text in
            guard let self else { return }
            Task { await self.sendPromptText(text, replyTo: self.lastTurnId) }
        }
        cards.compose = { [weak self] in self?.fillComposer($0, hint: $1) }
        cards.open = { NSWorkspace.shared.open($0) }
        cards.command = { [weak self] in try await self?.bridge.send(command: $0, fields: $1) }
        cards.started = { [weak self] in self?.askStarted($0) }
        cards.isStarting = { [weak self] in self?.isCardStarting = $0 }

        model.commands.attach = { [weak self] conversation, _ in try await self?.attach(to: conversation) }
        model.commands.reload = { [weak self] in try await self?.reloadThread(at: $0) }
        model.commands.answer = { [weak self] in try await self?.sendAnswer(conversationId: $0, answer: $1) }
        model.commands.copy = { [weak self] in self?.copyText($0) }
        model.commands.run = { [weak self] code, turn, block in
            guard let self else { return }
            Task { await self.runCode(code: code.source, lang: code.lang, codeIndex: code.number, turnId: turn, blockId: block) }
        }
        model.commands.sendToRemarkable = { [weak self] url, title, request in
            guard let self else { return }
            Task { await self.sendToRemarkable(url: url.absoluteString, title: title, requestId: request) }
        }
        model.commands.open = { [weak self] in self?.openLink($0) }
        model.commands.openProject = { [weak self] slug in
            guard let self else { return }
            Task { await self.openProject(slug) }
        }
        model.commands.compose = { [weak self] in self?.fillComposer($0, hint: nil) }
        return model
    }

    var pageLook: PageLook {
        let palette = themeManager.effectivePalette
        return PageLook(
            // Links have the second color in the style sheet. Here they are beside the links of cards,
            // which have the accent.
            isDark: themeManager.isDark, primaryRgb: palette.primaryRgb, secondaryRgb: palette.primaryRgb,
            onPrimaryHex: palette.onPrimaryHex, dropCap: bootFlags.dropCap, remarkable: bootFlags.remarkableAvailable,
            remarkableDir: bootFlags.remarkableDir, noOutput: copy.turn.noOutput
        )
    }

    static func accent(of palette: WallpaperPalette) -> Color {
        guard let (red, green, blue) = WallpaperPalette.parseRgbTriplet(palette.primaryRgb) else { return .accentColor }
        return Color(red: Double(red) / 255, green: Double(green) / 255, blue: Double(blue) / 255)
    }

    /// The bridge decides which files an answer may show.
    private func localImage(at url: URL) async -> (data: Data, mime: String)? {
        guard let image = try? await resolveLocalImage(uri: url.absoluteString) else { return nil }
        if let encoded = image.dataBase64, !encoded.isEmpty { return Data(base64Encoded: encoded).map { ($0, image.mime) } }
        guard let path = image.path, !path.isEmpty else { return nil }
        return await HCURLSchemeHandler.localFile(atPath: path).map { ($0, image.mime) }
    }

    private func fillComposer(_ text: String, hint: String?) {
        // What was typed stays.
        composerText = composerText.isEmpty ? text : composerText + "\n\n" + text
        triggerComposerFocus(hint: hint)
    }

    private func openLink(_ url: URL) {
        guard ["http", "https", "mailto"].contains(url.scheme?.lowercased()) else { return }
        NSWorkspace.shared.open(url)
    }

    func copyText(_ text: String) {
        handleCanvasMessage(["type": "copy", "text": text])
    }
}

/// The native view above the web canvas.
struct NativeConversationView: NSViewRepresentable {
    let model: ConversationModel
    let topInset: CGFloat
    let bottomInset: CGFloat

    func makeNSView(context: Context) -> ConversationView { model.view }

    func updateNSView(_ view: ConversationView, context: Context) {
        view.setInsets(top: topInset, bottom: bottomInset)
    }
}
