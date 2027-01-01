import AppKit
import Foundation
import UserNotifications
import ViewerShared

/// Shows what the daemon composed. Wording and buttons come with the notification.
@MainActor
public final class NotificationService: NSObject, UNUserNotificationCenterDelegate {
    /// Called when the user clicks a notification or one of its buttons that opens the turn.
    public var onOpenTurn: ((_ turnId: UInt64?, _ conversationId: UInt64?, _ focusComposer: Bool) -> Void)?

    /// Called when the user replies inline from a notification banner.
    public var onReply: ((_ conversationId: UInt64?, _ turnId: UInt64?, _ text: String, _ isQuestion: Bool) -> Void)?

    /// macOS knows buttons only as part of a category, so each set of buttons is one.
    private var categories: [String: UNNotificationCategory] = [:]

    public private(set) var authorizationGranted = false

    private var isBundledApp: Bool {
        guard let bundleId = Bundle.main.bundleIdentifier, !bundleId.isEmpty else {
            return false
        }
        return Bundle.main.bundleURL.pathExtension.lowercased() == "app"
    }

    public override init() {
        super.init()
    }

    /// Set the delegate and request authorization
    /// (no-op when running outside an `.app` bundle during dev/test runs).
    public func configure() {
        guard isBundledApp else { return }

        let center = UNUserNotificationCenter.current()
        center.delegate = self

        Task { [weak self] in
            // Notifications from before a restart keep their buttons.
            for category in await center.notificationCategories()
            where category.identifier.hasPrefix(Self.categoryPrefix) {
                self?.categories[category.identifier] = category
            }
            let granted = (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
            await MainActor.run {
                self?.authorizationGranted = granted
            }
        }
    }

    private static let categoryPrefix = "HC:"

    /// The category for these buttons, registered if it is new.
    private func category(for buttons: [NotificationButton]) async -> String {
        let actions = buttons.compactMap(Self.action)
        guard !actions.isEmpty else { return "" }
        let identifier = Self.categoryPrefix
            + actions.map { "\($0.identifier)=\($0.title)" }.joined(separator: ",")
        if categories[identifier] == nil {
            categories[identifier] = UNNotificationCategory(
                identifier: identifier,
                actions: actions,
                intentIdentifiers: [],
                options: []
            )
            let center = UNUserNotificationCenter.current()
            center.setNotificationCategories(Set(categories.values))
            // Setting them returns at once. Reading them back waits until they are
            // known, or else the first notification would have no buttons.
            _ = await center.notificationCategories()
        }
        return identifier
    }

    private static func action(_ button: NotificationButton) -> UNNotificationAction? {
        switch button.id {
        case "reply":
            return UNTextInputNotificationAction(
                identifier: button.id,
                title: button.label,
                options: [],
                textInputButtonTitle: SharedCopy.fallback.composer.send,
                textInputPlaceholder: "Reply…"
            )
        case "open", "details", "edit", "reveal":
            return UNNotificationAction(
                identifier: button.id, title: button.label, options: [.foreground])
        case "yes", "no", "copy", "dismiss":
            return UNNotificationAction(identifier: button.id, title: button.label, options: [])
        default:
            return nil
        }
    }

    /// Why no notification can be shown.
    private func obstacle() async -> String? {
        guard isBundledApp else { return "not running as an app" }
        let status = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
        guard status == .authorized || status == .provisional else {
            return "notifications are not allowed for Hey Computer"
        }
        return nil
    }

    /// Show what the app itself has to say. It has no sound, because it follows something that the
    /// user just did. What is not `lasting` leaves Notification Center once the banner is gone.
    /// Returns whether it could be shown.
    public func tell(_ message: String, lasting: Bool, revealing path: String? = nil) async -> Bool {
        guard await obstacle() == nil else { return false }

        let content = UNMutableNotificationContent()
        // "What failed: why"
        if let colon = message.range(of: ": "), message.distance(from: message.startIndex, to: colon.lowerBound) <= 60 {
            content.title = String(message[..<colon.lowerBound])
            content.body = String(message[colon.upperBound...])
        } else {
            content.title = "Hey Computer"
            content.body = message
        }
        content.interruptionLevel = .active
        content.threadIdentifier = "hey-computer"
        if let path {
            content.userInfo = ["path": path]
            content.categoryIdentifier = await category(
                for: [NotificationButton(id: "reveal", label: "Reveal in Finder")])
        }

        let center = UNUserNotificationCenter.current()
        let identifier = "app-\(UUID().uuidString)"
        do {
            try await center.add(UNNotificationRequest(identifier: identifier, content: content, trigger: nil))
        } catch {
            return false
        }
        if !lasting {
            Task {
                try? await Task.sleep(for: .seconds(8))
                center.removeDeliveredNotifications(withIdentifiers: [identifier])
            }
        }
        return true
    }

    /// Show a notification. Returns why it could not, so that the server can use
    /// another device.
    public func present(_ req: PresentNotificationRequest) async -> String? {
        if let obstacle = await obstacle() { return obstacle }

        let center = UNUserNotificationCenter.current()
        let content = UNMutableNotificationContent()
        content.title = req.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "Hey Computer"
            : req.title
        content.body = req.body

        let isLowUrgency = req.urgency.lowercased() == "low"

        content.sound = isLowUrgency ? nil : .default
        content.categoryIdentifier = await category(for: req.actions)
        if req.isQuestion {
            content.interruptionLevel = .timeSensitive
        } else if isLowUrgency {
            content.interruptionLevel = .passive
        } else {
            content.interruptionLevel = .active
        }

        if let convId = req.conversationId {
            content.threadIdentifier = "conv-\(convId)"
        } else if let turnId = req.turnId {
            content.threadIdentifier = "turn-\(turnId)"
        } else {
            content.threadIdentifier = "hey-computer"
        }

        var info: [String: Any] = [
            "text": req.fullText,
            "is_question": req.isQuestion,
        ]
        if let turnId = req.turnId {
            info["turn_id"] = NSNumber(value: turnId)
        }
        if let convId = req.conversationId {
            info["conversation_id"] = NSNumber(value: convId)
        }
        content.userInfo = info

        let identifier: String
        if let turnId = req.turnId {
            identifier = "turn-\(turnId)"
        } else if let convId = req.conversationId {
            identifier = "conv-\(convId)"
        } else {
            identifier = "hc-\(UUID().uuidString)"
        }

        let request = UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
        do {
            try await center.add(request)
            return nil
        } catch {
            return error.localizedDescription
        }
    }

    /// Dismiss delivered and pending notifications matching `turn_id` and/or `conversation_id`.
    public func dismiss(_ req: DismissNotificationRequest) async {
        guard isBundledApp else { return }

        let center = UNUserNotificationCenter.current()
        var identifiers = Set<String>()

        if let turnId = req.turnId {
            identifiers.insert("turn-\(turnId)")
        }
        if let convId = req.conversationId {
            identifiers.insert("conv-\(convId)")
        }

        let targetThreadId = req.conversationId.map { "conv-\($0)" }

        let delivered = await center.deliveredNotifications()
        for item in delivered {
            let content = item.request.content
            let itemConv = Self.extractUInt64(content.userInfo["conversation_id"])
            let itemTurn = Self.extractUInt64(content.userInfo["turn_id"])

            let matchesTurn = req.turnId != nil && itemTurn == req.turnId
            let matchesConv = req.conversationId != nil
                && (itemConv == req.conversationId || content.threadIdentifier == targetThreadId)
            if matchesTurn || matchesConv {
                identifiers.insert(item.request.identifier)
            }
        }

        let pending = await center.pendingNotificationRequests()
        for item in pending {
            let content = item.content
            let itemConv = Self.extractUInt64(content.userInfo["conversation_id"])
            let itemTurn = Self.extractUInt64(content.userInfo["turn_id"])

            let matchesTurn = req.turnId != nil && itemTurn == req.turnId
            let matchesConv = req.conversationId != nil
                && (itemConv == req.conversationId || content.threadIdentifier == targetThreadId)
            if matchesTurn || matchesConv {
                identifiers.insert(item.identifier)
            }
        }

        guard !identifiers.isEmpty else { return }
        let ids = Array(identifiers)
        center.removeDeliveredNotifications(withIdentifiers: ids)
        center.removePendingNotificationRequests(withIdentifiers: ids)
    }

    // MARK: - UNUserNotificationCenterDelegate

    public nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        if notification.request.content.interruptionLevel == .passive {
            return [.banner, .list]
        }
        return [.banner, .list, .sound]
    }

    public nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse
    ) async {
        let actionId = response.actionIdentifier
        let content = response.notification.request.content
        let text = (content.userInfo["text"] as? String) ?? content.body
        let isQuestion = (content.userInfo["is_question"] as? Bool) ?? false
        let turnId = Self.extractUInt64(content.userInfo["turn_id"])
        let convId = Self.extractUInt64(content.userInfo["conversation_id"])
        let replyText = (response as? UNTextInputNotificationResponse)?.userText
        let path = content.userInfo["path"] as? String

        await MainActor.run {
            if let path, actionId == "reveal" || actionId == UNNotificationDefaultActionIdentifier {
                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                return
            }
            switch actionId {
            case "yes":
                self.onReply?(convId, turnId, "Yes", isQuestion)

            case "no":
                self.onReply?(convId, turnId, "No", isQuestion)

            case "reply":
                let trimmed = (replyText ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                guard !trimmed.isEmpty else { return }
                self.onReply?(convId, turnId, trimmed, isQuestion)

            case "copy":
                Self.copy(text)

            case "edit":
                Self.copy(text)
                self.onOpenTurn?(turnId, convId, true)

            case "details":
                self.onOpenTurn?(turnId, convId, true)

            case "open", UNNotificationDefaultActionIdentifier:
                self.onOpenTurn?(turnId, convId, false)

            default:
                break
            }
        }
    }

    private static func copy(_ text: String) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }

    private nonisolated static func extractUInt64(_ raw: Any?) -> UInt64? {
        if let num = raw as? NSNumber {
            let v = num.int64Value
            return v > 0 ? UInt64(v) : nil
        }
        if let u = raw as? UInt64 {
            return u > 0 ? u : nil
        }
        if let i = raw as? Int {
            return i > 0 ? UInt64(i) : nil
        }
        if let s = raw as? String, let u = UInt64(s), u > 0 {
            return u
        }
        return nil
    }
}
