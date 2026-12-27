import Foundation

/// Which stretches of Markdown get a page. Pure, so that it can be tested
/// without one.
enum PagePlan {
    /// How far ahead of the visible area pages are made ready. A mount takes up
    /// to 0.1 s, and a fling makes some 10,000 points in a second.
    static let lookAhead: CGFloat = 1_500

    /// The pages for a window of this height: one-line answers with their
    /// prompts are some 135 points apart, two are made ready ahead and one is
    /// kept behind. An answer of ordinary length needs three or four.
    ///
    /// It limits only what is made ready. What is visible always gets a page,
    /// also when many short parts with tool steps between them are closer.
    static func limit(viewport: CGFloat) -> Int {
        Int((max(0, viewport) / 135).rounded(.up)) + 3
    }

    /// The indices of the slots that should have a page, the most urgent first.
    /// `slots` are in order, from top to bottom.
    static func wanted(
        _ slots: [Range<CGFloat>],
        visible: Range<CGFloat>,
        goingDown: Bool,
        limit: Int
    ) -> [Int] {
        let middle = (visible.lowerBound + visible.upperBound) / 2
        func distance(_ index: Int) -> CGFloat {
            max(slots[index].lowerBound - middle, middle - slots[index].upperBound, 0)
        }
        let seen = slots.indices.filter {
            slots[$0].lowerBound < visible.upperBound && slots[$0].upperBound > visible.lowerBound
        }
        let below = slots.indices.filter { slots[$0].lowerBound >= visible.upperBound }
        let above = Array(slots.indices.filter { slots[$0].upperBound <= visible.lowerBound }.reversed())
        let (ahead, behind) = goingDown ? (below, above) : (above, below)
        func isNear(_ index: Int) -> Bool {
            slots[index].lowerBound < visible.upperBound + lookAhead
                && slots[index].upperBound > visible.lowerBound - lookAhead
        }
        let wanted = seen.sorted { distance($0) < distance($1) }
            + ahead.prefix(2).filter(isNear)
            + behind.prefix(1).filter(isNear)
            + ahead.dropFirst(2).prefix { isNear($0) }
        return Array(wanted.prefix(max(limit, seen.count)))
    }
}
