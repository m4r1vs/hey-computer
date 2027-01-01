import CoreGraphics
import Testing
@testable import ViewerVoice

/// With events as macOS sends them, made up. No test makes a tap: that would ask for a permission.
struct HoldKeyTests {
    private static let left: UInt64 = 0x100108
    private static let right: UInt64 = 0x100110

    private var key = HoldKey()

    /// What of `events` the apps see, and what came of them.
    private mutating func play(_ events: HoldKey.Event...) -> (passed: [HoldKey.Event], changes: [HoldKey.Change]) {
        var (passed, changes) = ([HoldKey.Event](), [HoldKey.Change]())
        for event in events {
            let (swallows, change) = key.take(event)
            if !swallows { passed.append(event) }
            if let change { changes.append(change) }
        }
        return (passed, changes)
    }

    private func a(_ flags: UInt64 = left, isRepeat: Bool = false) -> HoldKey.Event {
        .down(key: HoldKey.a, flags: flags, isRepeat: isRepeat)
    }

    private let escape = HoldKey.Event.down(key: HoldKey.escape, flags: left, isRepeat: false)

    @Test mutating func aHoldIsSwallowedWithItsRepeats() {
        let (passed, changes) = play(.flags(Self.left), a(), a(isRepeat: true), a(isRepeat: true), .up(key: 0), .flags(0x100))
        #expect(passed == [.flags(Self.left), .flags(0x100)])
        #expect(changes == [.pressed, .released])
        #expect(!key.isHeld)
    }

    @Test mutating func commandLetGoFirstEndsItAndTheRestOfAIsSwallowed() {
        let (passed, changes) = play(
            .flags(Self.left), a(), .flags(0x100), a(0x100, isRepeat: true), .up(key: 0), a(0x100), .up(key: 0)
        )
        #expect(changes == [.pressed, .released])
        #expect(passed == [.flags(Self.left), .flags(0x100), a(0x100), .up(key: 0)])
    }

    @Test(arguments: [
        0x100, right, left | 0x10, left | 0x20002, left | 0x20004, left | 0x40001, left | 0x42000, left | 0x80020,
        left | 0x80040, left | 0x800000,
        // Made by a program that does not say which side it is.
        0x100000,
    ])
    mutating func otherKeysAreLeftAlone(_ flags: UInt64) {
        let (passed, changes) = play(a(flags), a(flags, isRepeat: true), .up(key: 0))
        #expect(passed.count == 3)
        #expect(changes.isEmpty)
    }

    @Test mutating func capsLockDoesNotMatter() {
        #expect(play(a(Self.left | 0x10000)).changes == [.pressed])
    }

    @Test mutating func aThatWasDownBeforeCommandIsNoPress() {
        let (passed, changes) = play(a(0x100), .flags(Self.left), a(isRepeat: true), .up(key: 0))
        #expect(passed.count == 4)
        #expect(changes.isEmpty)
    }

    @Test mutating func escapeThrowsAHoldAway() {
        let (passed, changes) = play(
            a(), escape, .down(key: 53, flags: Self.left, isRepeat: true), .up(key: 53), a(isRepeat: true), .up(key: 0)
        )
        #expect(passed.isEmpty)
        #expect(changes == [.pressed, .cancelled])
        // The next one belongs to the app in front.
        let next = play(escape, .up(key: 53))
        #expect(next.passed.count == 2)
        #expect(next.changes == [.escape])
    }

    @Test mutating func otherKeysPassDuringAHold() {
        let c = HoldKey.Event.down(key: 8, flags: Self.left, isRepeat: false)
        #expect(play(a(), c, .up(key: 8)).passed == [c, .up(key: 8)])
        #expect(key.isHeld)
    }

    /// After a minute, or because the screen is locked.
    @Test mutating func whatIsEndedElsewhereStaysSwallowedUntilItIsUp() {
        _ = play(a())
        key.end()
        let (passed, changes) = play(a(isRepeat: true), .up(key: 0), .flags(0x100))
        #expect(passed == [.flags(0x100)])
        #expect(changes.isEmpty)
        #expect(play(a()).changes == [.pressed])
    }

    /// macOS had turned the tap off.
    @Test mutating func aReleaseThatWasMissedDoesNotHoldForever() {
        _ = play(a())
        let change = key.lose()
        #expect(change == .cancelled)
        #expect(key.lose() == nil)
        #expect(play(a(), .up(key: 0)).changes == [.pressed, .released])
        #expect(play(a(0x100)).passed.count == 1)
    }

    /// The events themselves, without a tap.
    @Test func theTapReadsRealEvents() async throws {
        let tap = HoldKeyTap(isAllowed: { false })
        #expect(!tap.start())
        func event(_ key: CGKeyCode, _ isDown: Bool, _ flags: UInt64, isRepeat: Bool = false) throws -> CGEvent {
            let event = try #require(CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: isDown))
            event.flags = CGEventFlags(rawValue: flags)
            event.setIntegerValueField(.keyboardEventAutorepeat, value: isRepeat ? 1 : 0)
            return event
        }
        #expect(tap.take(.keyDown, try event(0, true, Self.left)))
        #expect(tap.take(.keyDown, try event(0, true, Self.left, isRepeat: true)))
        #expect(!tap.take(.keyDown, try event(8, true, Self.left)))
        #expect(!tap.take(.flagsChanged, try event(55, false, 0x100)))
        #expect(tap.take(.keyUp, try event(0, false, 0x100)))
        // Turned off by macOS, with a hold on and no permission any more.
        #expect(tap.take(.keyDown, try event(0, true, Self.left)))
        #expect(!tap.take(.tapDisabledByTimeout, try event(0, true, 0)))
        var changes: [HoldKey.Change] = []
        for await press in tap.presses {
            changes.append(press.change)
            if changes.count == 4 { break }
        }
        #expect(changes == [.pressed, .released, .pressed, .cancelled])
    }

    /// The system waits for this at every key. A frame is 8 ms.
    @Test func itIsFast() throws {
        let tap = HoldKeyTap(isAllowed: { false })
        let event = try #require(CGEvent(keyboardEventSource: nil, virtualKey: 8, keyDown: true))
        let time = ContinuousClock().measure { for _ in 0..<10_000 { _ = tap.take(.keyDown, event) } }
        #expect(time < .milliseconds(200), "\(time / 10_000) for one key")
        print("one key takes \(time / 10_000)")
    }
}
