import Foundation
import Observation
import ViewerLook

/// What the prompt shows of itself: the field that it is, or the drop that comes out of the menu bar for it.
@MainActor
@Observable
final class PromptScene {
    /// The composer is there, or on its way out of the drop.
    private(set) var isOpen: Bool
    /// The words of this hold are for the prompt, or nobody knows yet whom they are for.
    private(set) var hears = false
    /// A short word in the drop, when something went wrong.
    private(set) var word: String?
    /// How high the menu bar is, and where the middle of the face in it is in the window.
    var roof: CGFloat = 0
    var icon = CGPoint.zero

    @ObservationIgnored let stage = ComposerStage()
    @ObservationIgnored private var opened = ContinuousClock.now

    /// How long a short word stays, and the words in the field before they are sent.
    private static let wordStays = 1.6, wordsStay = 0.14

    init(isOpen: Bool = false) { self.isOpen = isOpen }

    /// The key is down. An open field listens itself.
    func listen() {
        (hears, word) = (true, nil)
        if !isOpen { stage.comeOut() }
    }

    /// The field, out of the drop if that is there. `isQuick` if nothing was said.
    func open(isQuick: Bool) {
        let wasHeld = hears
        (word, hears) = (nil, hears && !isQuick)
        guard !isOpen else { return }
        if !wasHeld { stage.comeOut() }
        isOpen = true
        opened = .now
        stage.becomeField(isQuick: isQuick)
    }

    /// The words are in the field, for long enough to be seen.
    func settle() async { try? await Task.sleep(until: opened + .seconds(ComposerStage.lands + Self.wordsStay)) }

    func forgetWords() { (hears, word) = (false, nil) }

    /// Shows a short word. Returns when it is time to go.
    func say(_ word: String) async {
        self.word = word
        try? await Task.sleep(for: .seconds(Self.wordStays))
    }

    /// Goes back into the menu bar, and says how many seconds that takes.
    func close(hasAnswer: Bool = false, sulks: Bool = false) -> Double {
        // Its words go with the drop.
        defer { forgetWords() }
        guard isOpen else {
            stage.leave(sulks: sulks)
            return ComposerStage.leaves
        }
        isOpen = false
        stage.close(hasAnswer: hasAnswer)
        return ComposerStage.closes
    }
}
