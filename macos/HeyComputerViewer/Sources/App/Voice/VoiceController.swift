import AppKit
import Observation
import ViewerShared
import ViewerVoice

/// Everything about speaking to Computer that is not drawn: the key to hold, dictation into the
/// composer, where the words go, the two sounds, and the spoken answers.
///
/// What is drawn reads `hold`, which has the states of the live feed of the Linux program, and `reader`.
@MainActor
@Observable
final class VoiceController {
    /// What the controller needs of the rest of the app, so that a test can stand in for it.
    struct Surroundings {
        /// What the prompt and the window show. Nil is what is not on the screen.
        var places: () -> (prompt: Destination.Place?, window: Destination.Place?)
        /// The prompt, or the drop that it comes out of.
        var show: (Moment) -> Void
        /// Returns when the words are in the field of the prompt.
        var settle: () async -> Void
        /// A window of this app has the keyboard.
        var hasKeyboard: () -> Bool
        /// `notNow` is for who does not want to hear of it again.
        var explain: (_ kind: VoicePermissions.Kind, _ notNow: @escaping () -> Void) -> Void
    }

    /// What is seen of a hold.
    enum Moment: Equatable {
        case held
        /// Nothing was said.
        case tapped
        /// The words are for the prompt, and then they are on their way.
        case spoken, sent
        /// The window has them, and there is nothing to see here.
        case handedOver
        case thrownAway
        /// With a short word.
        case failed(String)
    }

    /// Dictation into a composer. Its words are in the field, and not in `hold`: on Linux too, what is
    /// dictated into an app is not part of the feed.
    @MainActor
    final class Dictation {
        private(set) weak var target: AppState?
        /// What was typed before.
        fileprivate let typed: String
        /// What the field had last from here. If it has something else, somebody types.
        fileprivate var shown: String
        fileprivate(set) var level = 0.0
        fileprivate var end: CheckedContinuation<Void, Never>?

        fileprivate init(into target: AppState) {
            self.target = target
            (typed, shown) = (target.composerText, target.composerText)
        }
    }

    private(set) var hold = HoldState()
    private(set) var dictation: Dictation?
    /// macOS does not let the app see the key while another one is in front.
    private(set) var lacksKey = false

    let reader: Reader
    @ObservationIgnored let sounds: Sounds
    @ObservationIgnored let answers: SpokenAnswers
    @ObservationIgnored private let window: AppState
    @ObservationIgnored private let prompt: AppState
    @ObservationIgnored private let listener: Listener
    @ObservationIgnored private let microphone: Microphone?
    @ObservationIgnored private let surroundings: Surroundings
    @ObservationIgnored private let settings: UserDefaults
    @ObservationIgnored private let tap: HoldKeyTap
    @ObservationIgnored private var destination = Destination.new
    @ObservationIgnored private var press = (began: ContinuousClock.now, isSpace: false, isShort: false)
    @ObservationIgnored private var observers: [(NotificationCenter, any NSObjectProtocol)] = []
    @ObservationIgnored private var keys: Any?
    @ObservationIgnored private var waits: Task<Void, Never>?

    /// Dictation can be longer than a request: nobody has to keep a key down.
    private static let longestDictation: Duration = .seconds(300)
    nonisolated private static let language = "voiceLanguage"
    private static let declinedKey = "holdKeyDeclined"

    convenience init(window: AppState, prompt: AppState, surroundings: Surroundings) {
        let microphone = Microphone()
        self.init(
            window: window, prompt: prompt, surroundings: surroundings, settings: .standard, source: microphone,
            makeEar: Self.ear(.standard), voice: SystemVoice(), microphone: microphone
        )
    }

    init(
        window: AppState, prompt: AppState, surroundings: Surroundings, settings: UserDefaults,
        source: any SoundSource, makeEar: @escaping () -> any Ear, voice: any Voice, microphone: Microphone? = nil,
        tap: HoldKeyTap = HoldKeyTap()
    ) {
        (self.window, self.prompt, self.surroundings, self.settings) = (window, prompt, surroundings, settings)
        (self.microphone, self.tap) = (microphone, tap)
        listener = Listener(source: source, makeEar: makeEar)
        reader = Reader(voice: voice)
        sounds = Sounds(areOn: { [weak window] in window?.bootFlags.hasSounds == true }) { [weak window] in
            AssetResolver.resolveAsset(relativePath: $0, bootAssetsDir: window?.bootFlags.assetsDir)
        }
        answers = SpokenAnswers(reader: reader) { [weak window] text, part, isOver, hasCards in
            let data = try? await window?.bridge.send(command: "speakable", fields: [
                "text": .string(text), "part": .string(part), "isOver": .bool(isOver), "hasCards": .bool(hasCards),
            ])
            guard let sentences = data?["sentences"]?.arrayValue?.compactMap(\.stringValue) else { return nil }
            let language = (data?["lang"]?.stringValue).flatMap(SpokenLanguage.init)
            return .init(language: language ?? .en, sentences: sentences)
        } hasCards: { [weak prompt] turn in
            // Not by the bridge of the window, which takes what it loads for the thread on the page.
            let thread = try? await prompt?.bridge.send(
                command: "load_thread", fields: ["turn_id": .uint(turn)], as: ViewerThread.self
            )
            return thread?.turns.first { $0.turnId == turn }?.widgets.isEmpty == false
        }
        for (page, state) in [("window", window), ("prompt", prompt)] {
            state.voice = self
            state.onBridgeEvent = { [weak self] in self?.answers.take($0, from: page) }
        }
    }

    private static func ear(_ settings: UserDefaults) -> () -> any Ear {
        nonisolated(unsafe) let settings = settings
        return {
            DictationEar(
                vocabulary: Vocabulary.words, last: settings.string(forKey: language).flatMap(SpokenLanguage.init)
                    ?? (Locale.preferredLanguages.first?.hasPrefix("de") == true ? .de : .en)
            ) { settings.set($0.rawValue, forKey: language) }
        }
    }

    // MARK: The key

    func start() {
        observe()
        keys = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard event.keyCode == 53, let self, self.escape() else { return event }
            return nil
        }
        warmUp()
        Task { [weak self, presses = tap.presses] in
            for await press in presses { self?.take(press) }
        }
        if !startTap() {
            // At each start, until the reader says no: the key does something else in the app in front.
            if !settings.bool(forKey: Self.declinedKey) {
                surroundings.explain(.key) { [settings] in settings.set(true, forKey: Self.declinedKey) }
            }
            waitForPermission()
        }
    }

    func stop() {
        waits?.cancel()
        listener.cancel()
        reader.stop()
        tap.stop()
        if let keys { NSEvent.removeMonitor(keys) }
        keys = nil
        for (center, observer) in observers { center.removeObserver(observer) }
        observers = []
    }

    private func warmUp() {
        listener.prepare()
        if Microphone.isAllowed { microphone?.prepare() }
    }

    private func startTap() -> Bool {
        lacksKey = !tap.start()
        // Given and taken back: then it is worth saying again.
        if !lacksKey { settings.removeObject(forKey: Self.declinedKey) }
        return !lacksKey
    }

    /// macOS tells when the list of allowed apps changes, and a slow look makes up for a message that is lost.
    private func waitForPermission() {
        waits?.cancel()
        waits = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(15), tolerance: .seconds(5))
                guard let self, !self.startTap() else { return }
            }
        }
    }

    private func observe() {
        let here = NSWorkspace.shared.notificationCenter, everywhere = DistributedNotificationCenter.default()
        func on(_ center: NotificationCenter, _ name: Notification.Name, _ act: @escaping @MainActor (VoiceController) -> Void) {
            observers.append((center, center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { if let self { act(self) } }
            }))
        }
        // Nobody is listening to what is said then, or the key goes up unseen.
        on(everywhere, .init("com.apple.screenIsLocked")) { $0.abandon() }
        on(here, NSWorkspace.willSleepNotification) { $0.abandon() }
        on(here, NSWorkspace.sessionDidResignActiveNotification) { $0.abandon() }
        on(here, NSWorkspace.didWakeNotification) {
            $0.listener.prepareAgain()
            $0.revive()
        }
        on(everywhere, .init("com.apple.screenIsUnlocked")) { $0.revive() }
        on(everywhere, .init("com.apple.accessibility.api")) { voice in
            Task {
                // It comes before the list has changed.
                try? await Task.sleep(for: .milliseconds(500))
                voice.permissionChanged()
            }
        }
    }

    private func permissionChanged() {
        guard waits != nil || tap.isRunning else { return }
        if AXIsProcessTrusted() {
            if startTap() { waits?.cancel() }
        } else {
            tap.stop()
            lacksKey = true
            waitForPermission()
        }
    }

    private func revive() {
        microphone?.prepareAgain()
        lacksKey = !tap.revive()
        if lacksKey { waitForPermission() }
    }

    private func abandon() {
        tap.endHold()
        listener.cancel()
        answers.silence()
    }

    private func take(_ press: HoldKeyTap.Press) {
        switch press.change {
        case .pressed: pressed(at: press.time)
        case .released: released(at: press.time)
        case .cancelled: cancelled()
        // With a window of ours in front, the key comes by there and may mean something else.
        case .escape: if !surroundings.hasKeyboard(), !cancelled() { stopReading() }
        }
    }

    /// With Space it goes on with what the prompt shows.
    func pressed(at time: ContinuousClock.Instant = .now, isSpace: Bool = false) {
        // Else Computer hears itself.
        answers.silence()
        // What is on the screen now, not what is when the words are there.
        let places = surroundings.places()
        destination = isSpace ? Destination(from: places.prompt) : Destination(prompt: places.prompt, window: places.window)
        press = (time, isSpace, false)
        listener.begin(isKey: true, at: time) { [weak self] in self?.take($0) }
    }

    func released(at time: ContinuousClock.Instant = .now) {
        guard hold.isHeld else { return }
        press.isShort = press.began.duration(to: time) < HoldVerdict.shortest
        listener.end(at: time)
    }

    /// Until its text is there. True if there was something to cancel.
    @discardableResult
    func cancelled() -> Bool {
        guard hold.isHeld || hold.phase == .speech else { return false }
        listener.cancel()
        return true
    }

    private func take(_ event: HoldEvent) {
        let before = hold.phase
        hold.take(event)
        switch event.what {
        case .down: surroundings.show(.held)
        case .open: sounds.play(.listen)
        case .up(.speech):
            tap.endHold()
            surroundings.show(destination.isInWindow ? .handedOver : .spoken)
        case .up(.tap):
            tap.endHold()
            // An open field closes with a tap, and a longer silence changes nothing there.
            let isNothing = press.isSpace || !press.isShort && surroundings.places().prompt != nil
            surroundings.show(isNothing ? .thrownAway : .tapped)
        case .text(let text):
            if text.isEmpty { fail(prompt.copy.composer.nothingHeard, wasHeard: true) } else { send(text, to: destination) }
        case .failed(let reason):
            tap.endHold()
            let wasHeard = before == .speech
            guard let word = explain(reason) else { return surroundings.show(.thrownAway) }
            fail(word, wasHeard: wasHeard)
        case .cancelled: surroundings.show(.thrownAway)
        case .level, .words: break
        }
    }

    /// Says so in the drop, or in the window, once that was to have the words.
    private func fail(_ word: String, wasHeard: Bool) {
        if wasHeard, destination.isInWindow { window.showToast(word, kind: .warning) } else { surroundings.show(.failed(word)) }
    }

    /// The short word for it. Nil while macOS asks the user itself.
    private func explain(_ reason: HoldFailure) -> String? {
        guard reason == .microphone, !Microphone.isAllowed, microphone != nil else { return prompt.copy.voice.failed }
        guard Microphone.isUndecided else {
            surroundings.explain(.microphone) {}
            return prompt.copy.voice.microphoneTitle
        }
        Task { if await Microphone.ask() { warmUp() } }
        return nil
    }

    // MARK: Where the words go

    private func send(_ text: String, to destination: Destination) {
        sounds.play(.sent)
        let id = hold.id
        Task {
            if !destination.isInWindow {
                await surroundings.settle()
                // Closed meanwhile.
                guard surroundings.places().prompt != nil else { return }
                // Else the words there are those of the next one.
                if hold.id == id { surroundings.show(.sent) }
            }
            switch destination {
            case .answer(let conversation, let inWindow):
                await answer(conversation, text, on: inWindow ? window : prompt)
            case .conversation(let turn, let inWindow):
                await (inWindow ? window : prompt).sendPromptText(text, to: .turn(turn), isSpoken: true)
            case .new:
                if prompt.hasThread { prompt.leaveThread() }
                // With what the prompt was opened for.
                await prompt.sendPrompt(spoken: text)
            }
        }
    }

    private func answer(_ conversation: UInt64, _ text: String, on state: AppState) async {
        // Somebody can have answered it on another device, while this was being said.
        guard let question = state.conversation.openQuestion, question.conversation == conversation else {
            return await state.sendPromptText(text, to: .turn(conversation), isSpoken: true)
        }
        // Before it is sent: what Computer says to it can come before the reply.
        if let turn = state.conversation.waitingTurn { answers.adopt(turn: turn) }
        do {
            try await state.sendAnswer(conversationId: conversation, answer: text)
        } catch {
            state.composerText = Self.join(state.composerText, text)
            state.showToast("\(state.copy.composer.answerNotSent): \(error.localizedDescription)", kind: .error)
        }
    }

    // MARK: Into the composer

    func isDictating(into state: AppState) -> Bool { dictation?.target === state }
    func level(into state: AppState) -> Double {
        if let dictation { return dictation.target === state ? dictation.level : 0 }
        // The drop hears what is for the window too.
        return state === prompt ? hold.level : 0
    }

    /// The one button of an empty composer, and the same button while it listens.
    func toggleDictation(into state: AppState) {
        if isDictating(into: state) { return listener.end() }
        answers.silence()
        let dictation = Dictation(into: state)
        // Ends one into the other composer, with its words.
        listener.begin(isKey: false, longest: Self.longestDictation) { [weak self] event in
            if case .down = event.what { self?.dictation = dictation }
            self?.take(event, of: dictation)
        }
    }

    private func take(_ event: HoldEvent, of dictation: Dictation) {
        switch event.what {
        case .open: sounds.play(.listen)
        case .words(let final, let live): write(HoldState.join(final, live), of: dictation)
        case .text(let text):
            if text.isEmpty, let state = dictation.target { state.showToast(state.copy.composer.nothingHeard) }
            write(text, of: dictation)
            end(dictation)
        case .cancelled:
            write("", of: dictation)
            end(dictation)
        case .failed(let reason):
            end(dictation)
            let page = dictation.target ?? window
            if let word = explain(reason), reason != .microphone || Microphone.isAllowed { page.showToast(word, kind: .error) }
        case .level(let level): dictation.level = level
        case .down, .up: break
        }
    }

    /// Somebody types, or the field is not to be seen any more.
    func cancelDictation(into state: AppState) { if isDictating(into: state) { listener.cancel() } }

    /// The words after what was typed before, in the place of those that were there. What somebody has typed
    /// meanwhile stays as it is.
    private func write(_ words: String, of dictation: Dictation) {
        guard let state = dictation.target, state.composerText == dictation.shown else { return }
        dictation.shown = Self.join(dictation.typed, words)
        state.composerText = dictation.shown
    }

    private func end(_ dictation: Dictation) {
        if self.dictation === dictation { self.dictation = nil }
        dictation.end?.resume()
        dictation.end = nil
    }

    /// What is sent has the last words too.
    func finishDictation(into state: AppState) async {
        guard let dictation, dictation.target === state, dictation.end == nil else { return }
        await withCheckedContinuation {
            dictation.end = $0
            listener.end()
        }
    }

    private static func join(_ typed: String, _ words: String) -> String {
        guard !words.isEmpty else { return typed }
        return typed.isEmpty || typed.last?.isWhitespace == true ? typed + words : typed + " " + words
    }

    // MARK: Escape, and reading

    /// In a window of ours, before anything else gets it. True if there was something to stop.
    func escape() -> Bool {
        // With words for the prompt, Escape closes that, which throws them away as well.
        if dictation != nil || hold.isHeld || hold.phase == .speech && destination.isInWindow {
            listener.cancel()
            return true
        }
        return stopReading()
    }

    /// Also between two sentences, while the next one is being written. An answer of which nothing was
    /// said yet stays: Escape is a key that other apps use all the time, and here it closes the prompt.
    @discardableResult
    private func stopReading() -> Bool {
        guard reader.reading != nil else { return false }
        answers.silence()
        return true
    }

    /// The button at an answer of this page.
    func readAloud(turn: UInt64, text: String, on page: AppState) {
        Task { if await !answers.toggle(turn: turn, text: text) { page.showToast(page.copy.action.nothingToRead) } }
    }
}
