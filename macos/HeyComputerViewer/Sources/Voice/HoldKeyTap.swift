import ApplicationServices
import Foundation
import os

/// The event tap under `HoldKey`, on a thread of its own, so that no work of the app keeps a key waiting.
///
/// It needs the permission for Accessibility, and is made only when that is there: `start` never asks.
public final class HoldKeyTap: @unchecked Sendable {
    public struct Press: Equatable, Sendable {
        public let change: HoldKey.Change
        public let time: ContinuousClock.Instant
    }

    private struct State {
        var key = HoldKey()
        var port: CFMachPort?
        var loop: CFRunLoop?
    }

    public let presses: AsyncStream<Press>
    private let press: AsyncStream<Press>.Continuation
    private let state = OSAllocatedUnfairLock(uncheckedState: State())
    private let isAllowed: @Sendable () -> Bool

    public init(isAllowed: @escaping @Sendable () -> Bool = { AXIsProcessTrusted() }) {
        self.isAllowed = isAllowed
        (presses, press) = AsyncStream.makeStream()
    }

    public var isRunning: Bool { state.withLockUnchecked { $0.port != nil } }

    /// False without the permission, or if macOS does not give a tap.
    public func start() -> Bool {
        guard !isRunning else { return true }
        guard isAllowed() else { return false }
        let types: [CGEventType] = [.keyDown, .keyUp, .flagsChanged]
        let port = CGEvent.tapCreate(
            tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap,
            eventsOfInterest: types.reduce(0) { $0 | 1 << CGEventMask($1.rawValue) },
            callback: { _, type, event, me in
                let tap = Unmanaged<HoldKeyTap>.fromOpaque(me!).takeUnretainedValue()
                return tap.take(type, event) ? nil : Unmanaged.passUnretained(event)
            },
            userInfo: Unmanaged.passUnretained(self).toOpaque()
        )
        guard let port else { return false }
        state.withLockUnchecked { $0.port = port }
        nonisolated(unsafe) let source = CFMachPortCreateRunLoopSource(nil, port, 0)
        let runs = DispatchSemaphore(value: 0)
        let thread = Thread { [self] in
            CFRunLoopAddSource(CFRunLoopGetCurrent(), source, .commonModes)
            state.withLockUnchecked { $0.loop = CFRunLoopGetCurrent() }
            runs.signal()
            // Ends when the port is invalid, which takes the source away.
            CFRunLoopRun()
        }
        thread.name = "io.github.m4r1vs.hey-computer-viewer.hold-key"
        thread.qualityOfService = .userInteractive
        thread.start()
        runs.wait()
        return true
    }

    /// After a sleep or a lock, which macOS may have used to turn it off or to take it away without a word.
    public func revive() -> Bool {
        if let port = state.withLockUnchecked({ $0.port }) {
            if CFMachPortIsValid(port) {
                CGEvent.tapEnable(tap: port, enable: true)
                return true
            }
            stop()
        }
        return start()
    }

    public func stop() {
        let (port, loop, change) = state.withLockUnchecked { state in
            defer { (state.port, state.loop) = (nil, nil) }
            return (state.port, state.loop, state.key.lose())
        }
        if let port { CFMachPortInvalidate(port) }
        if let loop { CFRunLoopStop(loop) }
        if let change { tell(change) }
    }

    /// The hold is over for another reason than a key.
    public func endHold() { state.withLockUnchecked { $0.key.end() } }

    /// True for an event that is swallowed.
    func take(_ type: CGEventType, _ event: CGEvent) -> Bool {
        let key = event.getIntegerValueField(.keyboardEventKeycode)
        let input: HoldKey.Event
        switch type {
        case .keyDown:
            input = .down(
                key: key, flags: event.flags.rawValue, isRepeat: event.getIntegerValueField(.keyboardEventAutorepeat) != 0
            )
        case .keyUp: input = .up(key: key)
        case .flagsChanged: input = .flags(event.flags.rawValue)
        case .tapDisabledByTimeout, .tapDisabledByUserInput:
            turnOnAgain()
            return false
        default: return false
        }
        let (swallows, change) = state.withLockUnchecked { $0.key.take(input) }
        if let change { tell(change) }
        return swallows
    }

    /// macOS turns a tap off that was slow once. The release of the key may have gone by meanwhile.
    private func turnOnAgain() {
        // Without the permission it would be turned off again at once, and keys would wait each time.
        guard isAllowed() else { return stop() }
        let (port, change) = state.withLockUnchecked { ($0.port, $0.key.lose()) }
        if let change { tell(change) }
        if let port { CGEvent.tapEnable(tap: port, enable: true) }
    }

    private func tell(_ change: HoldKey.Change) { press.yield(Press(change: change, time: .now)) }
}
