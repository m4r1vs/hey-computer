import AppKit

/// Decides who gets a wheel gesture over a page: the page only what goes
/// sideways, for code and tables, and the conversation everything else.
///
/// One gesture has one receiver, momentum included. AppKit's scroll view takes
/// over all that follows the first event it gets, so an event that does not say
/// yet where the gesture goes is held back until one does.
struct WheelLatch<Event> {
    enum Receiver { case page, conversation }

    private var receiver: Receiver?
    private var held: [Event] = []

    /// What to deliver now, in order.
    mutating func route(
        _ event: Event,
        phase: NSEvent.Phase,
        momentum: NSEvent.Phase,
        dx: CGFloat,
        dy: CGFloat
    ) -> [(Event, Receiver)] {
        let sideways: Receiver? = dx == 0 && dy == 0 ? nil : abs(dx) > abs(dy) ? .page : .conversation
        if phase.isEmpty, momentum.isEmpty {
            // A mouse wheel, which has no gestures.
            return [(event, sideways ?? .conversation)]
        }
        if phase.contains(.mayBegin) {
            receiver = nil
            held = []
        } else if phase.contains(.began) {
            receiver = nil
        }
        if receiver == nil {
            guard let sideways else {
                if phase.contains(.cancelled) || phase.contains(.ended) {
                    held = []
                } else {
                    held.append(event)
                }
                return []
            }
            receiver = sideways
        }
        guard let receiver else { return [] }
        defer { held = [] }
        return (held + [event]).map { ($0, receiver) }
    }
}
