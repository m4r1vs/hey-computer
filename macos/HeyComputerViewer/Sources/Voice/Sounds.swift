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

    /// In the settings of the app. On, unless it is set to false.
    public static let setting = "voiceSounds"

    private let settings: UserDefaults
    private let file: (String) -> URL?
    private var players: [Name: AVAudioPlayer] = [:]

    public init(settings: UserDefaults = .standard, file: @escaping (String) -> URL?) {
        (self.settings, self.file) = (settings, file)
    }

    public var isOn: Bool {
        get { settings.object(forKey: Self.setting) as? Bool ?? true }
        set { settings.set(newValue, forKey: Self.setting) }
    }

    /// Without the file it stays silent.
    public func play(_ name: Name) {
        guard isOn, let player = player(name) else { return }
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
