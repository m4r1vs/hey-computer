import SwiftUI
import ViewerShared

extension Icon {
    var symbol: String {
        switch self {
        case .calendar: "calendar"
        case .clock: "clock"
        case .place: "mappin.and.ellipse"
        case .person: "person"
        case .chat: "bubble.left"
        case .mail: "envelope"
        case .video: "video"
        case .train: "tram"
        case .bus: "bus"
        case .task: "checklist"
        case .check: "checkmark"
        case .warning: "exclamationmark.triangle"
        case .error: "xmark.octagon"
        case .info: "info.circle"
        case .light: "lightbulb"
        case .music: "music.note"
        case .play: "play.fill"
        case .link: "link"
        case .code: "chevron.left.forwardslash.chevron.right"
        case .branch: "arrow.triangle.branch"
        case .memory: "brain"
        case .note: "note.text"
        }
    }
}

extension Tone {
    /// A color alone says little, so each that means something has a shape too. An
    /// accent only stands out.
    var symbol: String? {
        switch self {
        case .neutral, .accent: nil
        case .good: "checkmark.circle.fill"
        case .warn: "exclamationmark.triangle.fill"
        case .bad: "xmark.octagon.fill"
        }
    }

    /// For words. The colors of the system are made for symbols, and on a light card
    /// a small text in orange cannot be read.
    var textColor: Color? { color?.mix(with: .primary, by: 0.42) }

    var symbolStyle: AnyShapeStyle {
        if let color { return AnyShapeStyle(color) }
        return self == .accent ? AnyShapeStyle(.accentText) : AnyShapeStyle(.smallPrint)
    }

    var color: Color? {
        switch self {
        case .neutral, .accent: nil
        case .good: .green
        case .warn: .orange
        case .bad: .red
        }
    }
}
