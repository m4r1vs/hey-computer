import AppKit
import Foundation
import UserNotifications
import ViewerShared

@MainActor
public final class NotificationService: NSObject, UNUserNotificationCenterDelegate {
    public static let categoryTurn = "HC_TURN"
    public static let categoryQuestion = "HC_QUESTION"
    public static let actionCopy = "COPY_ACTION"
    public static let actionReply = "REPLY_ACTION"

    /// Called when the user clicks a delivered notification to open & focus that turn.
    public var onOpenTurn: ((_ turnId: UInt64?, _ conversationId: UInt64?) -> Void)?

    /// Called when the user replies inline from a notification banner.
    public var onReply: ((_ conversationId: UInt64?, _ turnId: UInt64?, _ text: String, _ isQuestion: Bool) -> Void)?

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

    /// Register notification categories, set delegate, and request authorization
    /// (no-op when running outside an `.app` bundle during dev/test runs).
    public func configure() {
        guard isBundledApp else { return }

        let center = UNUserNotificationCenter.current()
        center.delegate = self

        let copyAction = UNNotificationAction(
            identifier: Self.actionCopy,
            title: "Copy",
            options: []
        )
        let replyAction = UNTextInputNotificationAction(
            identifier: Self.actionReply,
            title: "Reply",
            options: [],
            textInputButtonTitle: "Send",
            textInputPlaceholder: "Reply…"
        )
        let answerAction = UNTextInputNotificationAction(
            identifier: Self.actionReply,
            title: "Answer",
            options: [],
            textInputButtonTitle: "Answer",
            textInputPlaceholder: "Type your answer…"
        )

        let turnCategory = UNNotificationCategory(
            identifier: Self.categoryTurn,
            actions: [copyAction, replyAction],
            intentIdentifiers: [],
            options: []
        )
        let questionCategory = UNNotificationCategory(
            identifier: Self.categoryQuestion,
            actions: [answerAction],
            intentIdentifiers: [],
            options: []
        )

        center.setNotificationCategories([turnCategory, questionCategory])

        Task { [weak self] in
            let granted = (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
            await MainActor.run {
                self?.authorizationGranted = granted
            }
        }
    }

    /// Present a native macOS notification matching `PresentNotificationRequest`.
    public func present(_ req: PresentNotificationRequest) async {
        guard isBundledApp else { return }

        let center = UNUserNotificationCenter.current()
        let content = UNMutableNotificationContent()
        content.title = req.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "Hey Computer"
            : req.title
        content.body = req.body

        let isLowUrgency = req.urgency.lowercased() == "low"
        let isQuestion = req.kind.lowercased() == "question"

        content.sound = isLowUrgency ? nil : .default
        content.categoryIdentifier = isQuestion ? Self.categoryQuestion : Self.categoryTurn
        if isQuestion {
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
            "body": req.body,
            "kind": req.kind,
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
        try? await center.add(request)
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
        let categoryId = content.categoryIdentifier
        let bodyText = (content.userInfo["body"] as? String) ?? content.body
        let turnId = Self.extractUInt64(content.userInfo["turn_id"])
        let convId = Self.extractUInt64(content.userInfo["conversation_id"])
        let replyText = (response as? UNTextInputNotificationResponse)?.userText

        await MainActor.run {
            switch actionId {
            case Self.actionCopy:
                let pb = NSPasteboard.general
                pb.clearContents()
                pb.setString(bodyText, forType: .string)

            case Self.actionReply:
                let trimmed = (replyText ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                guard !trimmed.isEmpty else { return }
                let isQuestion = categoryId == Self.categoryQuestion
                self.onReply?(convId, turnId, trimmed, isQuestion)

            case UNNotificationDefaultActionIdentifier:
                self.onOpenTurn?(turnId, convId)

            default:
                break
            }
        }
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
