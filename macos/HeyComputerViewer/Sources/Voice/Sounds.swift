import AVFoundation
import Foundation

/// The two short sounds: the microphone is open, and the request is sent.
@MainActor
public final class Sounds {
    public enum Name: String, CaseIterable, Sendable {
        case listen, sent

        /// Below `assets`, the same pair for all platforms.
        public var path: String { "sounds/\(rawValue).wav" }
    }

    /// `sounds` of `[present.speak]`, the same switch as on Linux.
    private let areOn: () -> Bool
    private let file: (String) -> URL?
    private var players: [Name: AVAudioPlayer] = [:]

    public init(areOn: @escaping () -> Bool, file: @escaping (String) -> URL?) {
        (self.areOn, self.file) = (areOn, file)
    }

    /// Without the file it stays silent.
    public func play(_ name: Name) {
        guard areOn(), let player = player(name) else { return }
        player.currentTime = 0
        player.play()
    }

    func player(_ name: Name) -> AVAudioPlayer? {
        if let player = players[name] { return player }
        let player = file(name.path).flatMap { try? AVAudioPlayer(contentsOf: $0) }
        players[name] = player
        return player
    }
}
