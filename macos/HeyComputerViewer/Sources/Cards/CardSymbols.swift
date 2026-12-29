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
        case .way: "figure.walk"
        case .bike: "bicycle"
        case .car: "car"
        case .plane: "airplane"
        case .again: "arrow.trianglehead.2.clockwise"
        case .globe: "globe"
        }
    }
}

extension Tone {
    /// A color alone says little, so each that means something has a shape too, and a
    /// warning has nothing else. An accent only stands out.
    var symbol: String? {
        switch self {
        case .neutral, .accent: nil
        case .good: "checkmark.circle.fill"
        case .warn: "exclamationmark.triangle.fill"
        case .bad: "xmark.octagon.fill"
        }
    }

    var textColor: Color? { color?.forWords }

    var symbolStyle: AnyShapeStyle {
        if let color { return AnyShapeStyle(color) }
        return self == .neutral ? AnyShapeStyle(.smallPrint) : AnyShapeStyle(.accentText)
    }

    var color: Color? {
        switch self {
        case .neutral, .accent, .warn: nil
        case .good: .success
        case .bad: .failure
        }
    }
}
