import Foundation
import Observation
import ViewerConversation
import ViewerShared

// MARK: - Declarative Content for Embedded Canvases

public enum CanvasDocument: Equatable, Sendable {
    case empty(title: String, subtitle: String)
    case projectHub(title: String, relPath: String, html: String)
    case markdown(title: String, filePath: String, html: String)
    case thread(ViewerThread)
}

public enum CanvasRole: Equatable, Sendable {
    case primary
    case embedded(id: String)
}

// MARK: - Canvas Bridge Target & Router

@MainActor
protocol CanvasEventTarget: AnyObject {
    var canvasRole: CanvasRole { get }
    func dispatchEvent(_ type: String, payload: [String: Any])
    func find(query: String, backwards: Bool, caseSensitive: Bool) async -> Bool
    func clearFind()
}

/// Coordinates host -> JS event dispatch and native `WKFindConfiguration` across
/// the primary thread/markdown canvas and any embedded project/schedule canvases,
/// without clobbering `AppState.onCanvasEvent`.
@MainActor
@Observable
public final class CanvasBridgeRouter {
    weak var primaryTarget: (any CanvasEventTarget)?
    private var embeddedTargets: [String: WeakCanvasTarget] = [:]
    public var activeEmbeddedId: String?
    public var lastFindMatched: Bool?
    /// The native view, while it shows the conversation instead of the primary canvas.
    @ObservationIgnored var native: () -> ConversationView? = { nil }

    private final class WeakCanvasTarget {
        weak var value: (any CanvasEventTarget)?
        init(_ value: any CanvasEventTarget) {
            self.value = value
        }
    }

    public init() {}

    func register(_ target: any CanvasEventTarget) {
        switch target.canvasRole {
        case .primary:
            primaryTarget = target
        case .embedded(let id):
            embeddedTargets[id] = WeakCanvasTarget(target)
            activeEmbeddedId = id
        }
    }

    func unregister(_ target: any CanvasEventTarget) {
        switch target.canvasRole {
        case .primary:
            if primaryTarget === target {
                primaryTarget = nil
            }
        case .embedded(let id):
            if embeddedTargets[id]?.value === target || embeddedTargets[id]?.value == nil {
                embeddedTargets.removeValue(forKey: id)
            }
            if activeEmbeddedId == id {
                activeEmbeddedId = nil
            }
        }
    }

    /// Route an event emitted by `AppState.onCanvasEvent` to the appropriate canvas(es).
    public func routeAppStateEvent(type: String, payload: [String: Any], selectedTab: SidebarTab) {
        pruneDeadTargets()

        let broadcastTypes: Set<String> = [
            "theme_changed",
            "palette_changed",
            "set_boot_flags",
            "code_run_started",
            "code_run_finished",
            "remarkable_result",
            "widget_ack",
        ]

        if broadcastTypes.contains(type) {
            primaryTarget?.dispatchEvent(type, payload: payload)
            for box in embeddedTargets.values {
                box.value?.dispatchEvent(type, payload: payload)
            }
            return
        }

        if type == "project_hub_loaded" {
            if let embedded = activeEmbeddedTarget(preferredPrefix: "project") {
                embedded.dispatchEvent(type, payload: payload)
            }
            return
        }

        if type == "thread_loaded" && selectedTab == .schedules {
            if let embedded = activeEmbeddedTarget(preferredPrefix: "schedule") {
                embedded.dispatchEvent(type, payload: payload)
            }
            return
        }

        primaryTarget?.dispatchEvent(type, payload: payload)
    }

    public func setPrimaryInsets(top: CGFloat, bottom: CGFloat) {
        let payload: [String: Any] = [
            "type": "set_insets",
            "top": Int(max(0, top.rounded())),
            "bottom": Int(max(0, bottom.rounded())),
        ]
        primaryTarget?.dispatchEvent("set_insets", payload: payload)
    }

    @discardableResult
    public func find(
        query: String,
        backwards: Bool = false,
        caseSensitive: Bool = false,
        selectedTab: SidebarTab
    ) async -> Bool {
        if selectedTab == .threads, let view = native() {
            guard !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                view.endFind()
                lastFindMatched = nil
                return false
            }
            let matched = await view.find(query, backwards: backwards, caseSensitive: caseSensitive)
            lastFindMatched = matched
            return matched
        }
        guard let target = activeFindTarget(for: selectedTab) else {
            lastFindMatched = nil
            return false
        }
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            target.clearFind()
            lastFindMatched = nil
            return false
        }
        let matched = await target.find(query: query, backwards: backwards, caseSensitive: caseSensitive)
        lastFindMatched = matched
        return matched
    }

    public func clearFind(selectedTab: SidebarTab) {
        native()?.endFind()
        lastFindMatched = nil
        primaryTarget?.clearFind()
        for box in embeddedTargets.values {
            box.value?.clearFind()
        }
        _ = selectedTab
    }

    private func activeFindTarget(for selectedTab: SidebarTab) -> (any CanvasEventTarget)? {
        pruneDeadTargets()
        switch selectedTab {
        case .projects:
            return activeEmbeddedTarget(preferredPrefix: "project") ?? primaryTarget
        case .schedules:
            return activeEmbeddedTarget(preferredPrefix: "schedule") ?? primaryTarget
        default:
            return primaryTarget
        }
    }

    private func activeEmbeddedTarget(preferredPrefix: String) -> (any CanvasEventTarget)? {
        if let activeId = activeEmbeddedId,
           activeId.hasPrefix(preferredPrefix),
           let target = embeddedTargets[activeId]?.value
        {
            return target
        }
        for (id, box) in embeddedTargets where id.hasPrefix(preferredPrefix) {
            if let target = box.value {
                return target
            }
        }
        return nil
    }

    private func pruneDeadTargets() {
        embeddedTargets = embeddedTargets.filter { $0.value.value != nil }
    }
}
