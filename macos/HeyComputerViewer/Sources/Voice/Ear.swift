import Foundation

/// Words of a hold that still goes on.
public struct LiveWords: Equatable, Sendable {
    public var final: String
    public var live: String

    public init(final: String, live: String) { (self.final, self.live) = (final, live) }
}

/// Makes words of the sound of one hold. Of the real one see `DictationEar`.
public protocol Ear: AnyObject, Sendable {
    /// What can be done before the sound is there.
    func prepare() async throws
    /// Takes up what was heard already. `words` is told of every change.
    func listen(_ words: @escaping @Sendable (LiveWords) -> Void) async throws
    /// 16 kHz, one channel. It can come before `listen`.
    func hear(_ samples: [Int16])
    /// No sound comes after this. The text can be empty.
    func finish() async throws -> String
    func cancel() async
}

/// Where the sound comes from. Both calls return at once, and are carried out in order.
public protocol SoundSource: Sendable {
    func start(_ take: @escaping @Sendable (SoundEvent) -> Void)
    /// `done` once no sound can come any more.
    func stop(_ done: @escaping @Sendable () -> Void)
}

public enum SoundEvent: Sendable {
    /// 16 kHz, one channel.
    case samples([Int16])
    case failed
}
