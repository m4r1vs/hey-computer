import Foundation

/// Left Command+A as a key to hold, decided from one key event after the other.
///
/// It compares keys and does nothing else, because the whole system waits for each answer.
public struct HoldKey: Sendable {
    public enum Event: Equatable, Sendable {
        /// `flags` as in `CGEventFlags`, with the bits that tell left from right.
        case down(key: Int64, flags: UInt64, isRepeat: Bool)
        case up(key: Int64)
        case flags(UInt64)
    }

    public enum Change: Equatable, Sendable {
        case pressed
        case released
        /// By Escape, or because its end may have been missed.
        case cancelled
        /// Escape outside of a hold. It goes on to the app in front.
        case escape
    }

    static let a: Int64 = 0
    static let escape: Int64 = 53
    /// Of `NX_DEVICELCMDKEYMASK` and its like.
    static let leftCommand: UInt64 = 0x08
    /// Right Command, and each Shift, Control and Option, by side and in general, and Fn.
    static let others: UInt64 = 0x10 | 0x02 | 0x04 | 0x01 | 0x2000 | 0x20 | 0x40
        | 0x20000 | 0x40000 | 0x80000 | 0x80_0000

    public private(set) var isHeld = false
    /// From its press to its release, longer than the hold if Command was let go first. If the release
    /// was missed, the next press that is no repeat puts it right.
    private var hasA = false
    private var hasEscape = false

    public init() {}

    /// `swallows` is true for an event that no app may see.
    public mutating func take(_ event: Event) -> (swallows: Bool, change: Change?) {
        switch event {
        case .down(Self.a, _, isRepeat: true):
            return (hasA, nil)
        case .down(Self.a, let flags, _):
            guard flags & Self.leftCommand != 0, flags & Self.others == 0 else {
                // Its release was missed.
                hasA = false
                return (false, abandon())
            }
            hasA = true
            if isHeld { return (true, nil) }
            isHeld = true
            return (true, .pressed)
        case .down(Self.escape, _, let isRepeat):
            if isRepeat { return (hasEscape, nil) }
            hasEscape = isHeld
            return (isHeld, abandon() ?? .escape)
        case .down:
            return (false, nil)
        case .up(Self.a):
            defer { hasA = false }
            return (hasA, release())
        case .up(Self.escape):
            defer { hasEscape = false }
            return (hasEscape, nil)
        case .up:
            return (false, nil)
        case .flags(let flags):
            return (false, flags & Self.leftCommand == 0 ? release() : nil)
        }
    }

    /// Over, for another reason than a key. What is still down stays with us until it is up.
    public mutating func end() { isHeld = false }

    /// Events were missed, and the release may have been one of them.
    public mutating func lose() -> Change? { abandon() }

    private mutating func release() -> Change? {
        guard isHeld else { return nil }
        isHeld = false
        return .released
    }

    private mutating func abandon() -> Change? {
        guard isHeld else { return nil }
        isHeld = false
        return .cancelled
    }
}
