import Foundation

/// Single keyboard shortcut entry displayed in the `?` Shortcuts cheat-sheet.
public struct ViewerShortcutItem: Identifiable, Equatable, Sendable {
    public let id: String
    public let keys: [String]
    public let description: String
    public let platforms: String?

    public init(
        id: String,
        keys: [String],
        description: String,
        platforms: String? = nil
    ) {
        self.id = id
        self.keys = keys
        self.description = description
        self.platforms = platforms
    }
}

/// Logical group of shortcuts displayed in the `?` Shortcuts cheat-sheet.
public struct ViewerShortcutSection: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let items: [ViewerShortcutItem]

    public init(id: String, title: String, items: [ViewerShortcutItem]) {
        self.id = id
        self.title = title
        self.items = items
    }
}

/// Canonical single-source-of-truth registry of all `hey-computer-viewer`
/// keyboard shortcuts (mirrors `docs/VIEWER_SHORTCUTS.md`).
public enum ViewerShortcutRegistry {
    /// Exact 5-step `Escape` dismissal precedence chain.
    /// `Escape` never cancels an active streaming turn.
    public static let escapePrecedenceSteps: [String] = [
        "Blur active text input (composer, search field, or in-page editable control)",
        "Close active modal overlay or sheet (Shortcuts, Export, Snippet Confirmation)",
        "Close the sidebar",
        "Close the floating Find bar",
        "Hide the Hey Computer window",
    ]

    public static let sections: [ViewerShortcutSection] = [
        ViewerShortcutSection(
            id: "escape",
            title: "Escape Precedence (5-Step)",
            items: [
                ViewerShortcutItem(
                    id: "escape-chain",
                    keys: ["Esc"],
                    description: "Blur input → Close overlay/sheet → Close sidebar → Close find bar → Hide window (never cancels an active stream)"
                ),
            ]
        ),
        ViewerShortcutSection(
            id: "navigation",
            title: "Navigation & Scrolling (Normal Mode)",
            items: [
                ViewerShortcutItem(
                    id: "nav-scroll-line",
                    keys: ["j", "k"],
                    description: "Scroll down / up smoothly"
                ),
                ViewerShortcutItem(
                    id: "nav-scroll-halfpage",
                    keys: ["Ctrl+d", "Ctrl+u"],
                    description: "Scroll half-page down / up"
                ),
                ViewerShortcutItem(
                    id: "nav-scroll-line-up",
                    keys: ["Ctrl+y"],
                    description: "Scroll one line up"
                ),
                ViewerShortcutItem(
                    id: "nav-scroll-extremes",
                    keys: ["gg", "G"],
                    description: "Jump to top / bottom of document"
                ),
                ViewerShortcutItem(
                    id: "nav-scroll-keys-line",
                    keys: ["↓", "↑"],
                    description: "Scroll the conversation down / up by a line",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "nav-scroll-keys-page",
                    keys: ["Space", "⇧Space"],
                    description: "Scroll the conversation down / up by a page",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "nav-scroll-keys-pgdn",
                    keys: ["PgDn", "PgUp"],
                    description: "Scroll the conversation down / up by a page",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "nav-scroll-keys-ends",
                    keys: ["Home", "End"],
                    description: "Go to the start / end of the conversation",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "nav-jump-history",
                    keys: ["Ctrl+o", "Ctrl+i"],
                    description: "Jump back / forward in scroll & view history"
                ),
            ]
        ),
        ViewerShortcutSection(
            id: "search",
            title: "Search & Find",
            items: [
                ViewerShortcutItem(
                    id: "search-find",
                    keys: ["/", "⌘F", "Ctrl+f"],
                    description: "Find in page (or focus sidebar search when sidebar is open)"
                ),
                ViewerShortcutItem(
                    id: "search-next-prev",
                    keys: ["n", "N"],
                    description: "Jump to next / previous find match"
                ),
                ViewerShortcutItem(
                    id: "search-recall",
                    keys: ["⌘K"],
                    description: "Open sidebar and focus conversation search",
                    platforms: "macOS"
                ),
            ]
        ),
        ViewerShortcutSection(
            id: "actions",
            title: "Composer & Actions",
            items: [
                ViewerShortcutItem(
                    id: "action-focus-composer",
                    keys: ["i", "c", "⌘L"],
                    description: "Focus the bottom prompt composer"
                ),
                ViewerShortcutItem(
                    id: "action-new-thread",
                    keys: ["⌘N"],
                    description: "Start a new conversation",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "action-copy-md",
                    keys: ["y"],
                    description: "Copy selected text or latest answer as Markdown"
                ),
                ViewerShortcutItem(
                    id: "action-copy-latest",
                    keys: ["⌘⇧C"],
                    description: "Copy latest answer as Markdown",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "action-copy-plain",
                    keys: ["Y"],
                    description: "Copy selected text or latest answer as plain text"
                ),
                ViewerShortcutItem(
                    id: "action-copy-id",
                    keys: ["#"],
                    description: "Copy active conversation / turn ID (#<id>)"
                ),
                ViewerShortcutItem(
                    id: "action-save-vault",
                    keys: ["v"],
                    description: "Save latest answer to Obsidian vault"
                ),
                ViewerShortcutItem(
                    id: "action-export",
                    keys: ["Ctrl+e", "⌘E"],
                    description: "Export answer or conversation (.md / .txt / .html / .pdf)"
                ),
                ViewerShortcutItem(
                    id: "action-toggle-turn-info",
                    keys: ["I"],
                    description: "Toggle turn metadata info strip"
                ),
                ViewerShortcutItem(
                    id: "action-toggle-drop-cap",
                    keys: ["D"],
                    description: "Toggle editorial drop caps"
                ),
                ViewerShortcutItem(
                    id: "action-shortcuts",
                    keys: ["?"],
                    description: "Toggle keyboard shortcuts cheat-sheet"
                ),
                ViewerShortcutItem(
                    id: "action-hide-window",
                    keys: ["q", "Ctrl+q", "Ctrl+w"],
                    description: "Hide Hey Computer window (Normal mode; Ctrl+w deletes word in inputs)"
                ),
            ]
        ),
        ViewerShortcutSection(
            id: "sidebar",
            title: "Sidebar Navigation",
            items: [
                ViewerShortcutItem(
                    id: "sidebar-history",
                    keys: ["h"],
                    description: "Toggle Conversations sidebar"
                ),
                ViewerShortcutItem(
                    id: "sidebar-projects",
                    keys: ["p"],
                    description: "Open Projects tab in sidebar"
                ),
                ViewerShortcutItem(
                    id: "sidebar-schedules",
                    keys: ["s"],
                    description: "Open Schedules tab in sidebar"
                ),
                ViewerShortcutItem(
                    id: "sidebar-memory",
                    keys: ["m", "M"],
                    description: "Open Memory editor"
                ),
                ViewerShortcutItem(
                    id: "sidebar-tabs-cmd",
                    keys: ["⌘1", "⌘2", "⌘3", "⌘4", "⌘5"],
                    description: "Switch sidebar tab: Conversations / Projects / Schedules / Memory / Coding",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "sidebar-move",
                    keys: ["j", "k", "↓", "↑", "Ctrl+n", "Ctrl+p"],
                    description: "Move sidebar selection down / up"
                ),
                ViewerShortcutItem(
                    id: "sidebar-activate",
                    keys: ["Enter"],
                    description: "Open the currently selected sidebar item"
                ),
            ]
        ),
        ViewerShortcutSection(
            id: "editing",
            title: "Composer & Memory Editing",
            items: [
                ViewerShortcutItem(
                    id: "edit-send",
                    keys: ["Enter"],
                    description: "Send prompt (or queue follow-up while streaming)"
                ),
                ViewerShortcutItem(
                    id: "edit-newline",
                    keys: ["Shift+Enter"],
                    description: "Insert a newline in the composer"
                ),
                ViewerShortcutItem(
                    id: "edit-steer",
                    keys: ["⌥Enter"],
                    description: "Interrupt and steer the active stream immediately"
                ),
                ViewerShortcutItem(
                    id: "edit-select-all",
                    keys: ["⌘A", "Ctrl+a"],
                    description: "Select all text in the input",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "edit-delete-word",
                    keys: ["Ctrl+w"],
                    description: "Delete word backward inside text inputs"
                ),
                ViewerShortcutItem(
                    id: "edit-paste",
                    keys: ["⌘V"],
                    description: "Paste text, local files, or clipboard screenshots into composer",
                    platforms: "macOS"
                ),
                ViewerShortcutItem(
                    id: "edit-save-memory",
                    keys: ["⌘S", "Ctrl+s"],
                    description: "Save Memory or Project Memory"
                ),
            ]
        ),
    ]

    /// Filter shortcut sections by key chord or description text.
    public static func filteredSections(matching query: String) -> [ViewerShortcutSection] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !needle.isEmpty else { return sections }
        return sections.compactMap { section in
            let matched = section.items.filter { item in
                item.description.lowercased().contains(needle)
                    || item.keys.contains(where: { $0.lowercased().contains(needle) })
                    || (item.platforms?.lowercased().contains(needle) ?? false)
            }
            return matched.isEmpty ? nil : ViewerShortcutSection(id: section.id, title: section.title, items: matched)
        }
    }
}
