import AppKit
import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerMarkdown
import ViewerShared

private let maxLocalImageBytes = 50 * 1024 * 1024

private func readBoundedLocalFile(atPath path: String) -> Data? {
    let fm = FileManager.default
    guard let attrs = try? fm.attributesOfItem(atPath: path),
          let fileType = attrs[.type] as? FileAttributeType,
          fileType == .typeRegular,
          let sizeNum = attrs[.size] as? NSNumber,
          sizeNum.intValue <= maxLocalImageBytes
    else {
        return nil
    }
    return try? Data(contentsOf: URL(fileURLWithPath: path))
}

/// Where the reader was in the thread that the window opens again.
enum SavedReading {
    private static let key = "nativeConversationPlace"

    private struct SavedPlace: Codable {
        var opened: UInt64
        var place: ConversationView.ReadingPlace
    }

    /// For the thread that is opened by this turn. What the bridge keeps is a distance from the top,
    /// which means nothing before all heights are known.
    static func place(openedBy turn: UInt64) -> ConversationView.Place? {
        guard let data = UserDefaults.standard.data(forKey: key),
              let saved = try? JSONDecoder().decode(SavedPlace.self, from: data), saved.opened == turn
        else { return nil }
        return .reading(saved.place)
    }

    static func save(_ place: ConversationView.ReadingPlace?, openedBy turn: UInt64?) {
        let data = turn.flatMap { turn in place.flatMap { try? JSONEncoder().encode(SavedPlace(opened: turn, place: $0)) } }
        UserDefaults.standard.set(data, forKey: key)
    }
}

/// Where a document or an answer is shown beside the conversation.
enum DetailPage: String {
    case hub, subpage, schedule
}

extension AppState {
    /// That of the window or the prompt, or one of its `DetailPage`s.
    func makeConversation(of page: DetailPage? = nil) -> ConversationModel {
        let cards = CardContext(
            images: CardImageLoader(scene: { [weak self] in
                AssetResolver.resolveAsset(relativePath: "scenes/\($0.rawValue).webp", bootAssetsDir: self?.bootFlags.assetsDir)
            }),
            copy: copy.card, code: AssetResolver.codeColors(bootAssetsDir: bootFlags.assetsDir), accent: themeManager.accent
        )
        let model = ConversationModel(
            assets: MarkdownAssets(
                file: { [weak self] name in
                    AssetResolver.resolveAsset(relativePath: name, bootAssetsDir: self?.bootFlags.assetsDir)
                        .flatMap { try? Data(contentsOf: $0) }
                },
                image: { [weak self] in await self?.localImage(at: $0) }
            ),
            look: pageLook, cards: cards, copy: copy, name: page.map { "\($0.rawValue):" } ?? ""
        )
        // Nothing can be asked beside the conversation. It goes on there, from the turn of the page.
        let target: @MainActor () -> Target? = { [weak self, weak model] in
            guard let self else { return nil }
            guard let page else { return .page(self.page.number) }
            if let turn = model?.lastTurn { return .turn(turn) }
            return .new(project: page == .schedule ? nil : self.selectedProject?.summary.slug)
        }
        cards.send = { [weak self] text in
            guard let self, let target = target() else { return }
            Task { await self.sendPromptText(text, to: target) }
        }
        let compose: @MainActor (String, String?) -> Void = { [weak self] text, hint in
            guard let self, let target = target() else { return }
            let number = self.open(target)
            Task {
                // The composer is that of another conversation otherwise. The card still has the text.
                guard await self.arrive(at: number) == .there else { return }
                self.fillComposer(text, hint: hint)
            }
        }
        cards.compose = compose
        cards.open = { NSWorkspace.shared.open($0) }
        cards.command = { [weak self] command, fields in
            // The daemon may have to read a large photo from a slow disk, or the bridge the server's.
            try await self?.bridge.send(command: command, fields: fields, timeout: .seconds(command == "card_picture" ? 120 : 30))
        }
        cards.started = { [weak self] data in
            guard let self else { return }
            self.askStarted(data)
            // By the number of the new turn: a thread that is loaded by another one can lack it for a moment.
            guard page != nil, let turn = data["turnId"]?.uint64Value else { return }
            Task { await self.selectTurn(turn) }
        }
        if page == nil {
            cards.isStarting = { [weak self] in self?.isCardStarting = $0 }
            model.onAwaitingAnswer = { [weak self] in self?.isAwaitingAnswer = $0 }
            model.commands.attach = { [weak self] conversation, _ in try await self?.attach(to: conversation) }
            model.commands.reload = { [weak self] in try await self?.reloadThread(at: $0) }
        } else {
            cards.isStarting = { [weak model] in model?.isSending = $0 }
        }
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
            var request = OpenRequest()
            request.project = slug
            self?.open(request) { await $0.openProject(slug) }
        }
        model.commands.openSchedule = { [weak self] name in
            var request = OpenRequest()
            request.schedule = name
            self?.open(request) { await $0.openSchedule(name) }
        }
        model.commands.compose = { compose($0, nil) }
        return model
    }

    /// The prompt shows a thread and nothing else.
    private func open(_ request: OpenRequest, here: @escaping @MainActor (AppState) async -> Void) {
        if isPrompt { onOpenInWindow?(request) } else { Task { await here(self) } }
    }

    var pageLook: PageLook {
        let palette = themeManager.effectivePalette
        return PageLook(
            // Links have the second color in the style sheet. Here that is the first one as well, moved
            // until it can be read, as in the links of cards.
            isDark: themeManager.isDark, primaryRgb: palette.primaryRgb,
            secondaryRgb: AccentText.rgb(of: themeManager.accent, isDark: themeManager.isDark),
            onPrimaryHex: palette.onPrimaryHex, dropCap: bootFlags.dropCap, remarkable: bootFlags.remarkableAvailable,
            remarkableDir: bootFlags.remarkableDir, noOutput: copy.turn.noOutput
        )
    }

    /// The bridge decides which files an answer may show.
    private func localImage(at url: URL) async -> (data: Data, mime: String)? {
        guard let image = try? await resolveLocalImage(uri: url.absoluteString) else { return nil }
        if let encoded = image.dataBase64, !encoded.isEmpty { return Data(base64Encoded: encoded).map { ($0, image.mime) } }
        guard let path = image.path, !path.isEmpty else { return nil }
        let data = await Task.detached(priority: .userInitiated) {
            readBoundedLocalFile(atPath: path)
        }.value
        return data.map { ($0, image.mime) }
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
        guard !text.isEmpty else { return }
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        showToast("Copied to clipboard", kind: .success)
    }
}

/// The view of a conversation, which outlives every place that shows it.
struct ConversationHost: NSViewRepresentable {
    /// Of two places that change over, both can be there for a moment. The older one must not take the
    /// view along when it goes.
    final class Holder: NSView {
        override var isFlipped: Bool { true }

        override func setFrameSize(_ size: NSSize) {
            super.setFrameSize(size)
            subviews.first?.frame = bounds
        }
    }

    let model: ConversationModel
    let topInset: CGFloat
    let bottomInset: CGFloat
    /// See `ConversationView.setInsets`.
    var changesHeight: CGFloat = 0

    func makeNSView(context: Context) -> Holder {
        let holder = Holder()
        model.view.frame = holder.bounds
        holder.addSubview(model.view)
        return holder
    }

    func updateNSView(_ holder: Holder, context: Context) {
        guard model.view.superview === holder else { return }
        model.view.setInsets(top: topInset, bottom: bottomInset, changesHeight: changesHeight)
    }
}

/// The shadows of what a conversation without a page lies on. See `SheetShadows`.
struct ConversationShadows: NSViewRepresentable {
    let model: ConversationModel

    func makeNSView(context: Context) -> ConversationHost.Holder {
        let holder = ConversationHost.Holder()
        model.view.shadows.frame = holder.bounds
        holder.addSubview(model.view.shadows)
        return holder
    }

    func updateNSView(_ holder: ConversationHost.Holder, context: Context) {}
}
