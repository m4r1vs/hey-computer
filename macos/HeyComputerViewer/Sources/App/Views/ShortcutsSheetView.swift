import SwiftUI
import ViewerCards
import ViewerShared

/// What the keys do. All of them are in `docs/VIEWER_SHORTCUTS.md`.
struct ShortcutsSheetView: View {
    let copy: SharedCopy
    let onClose: () -> Void

    var body: some View {
        let words = copy.shortcuts
        VStack(alignment: .leading, spacing: 18) {
            SheetHead(title: copy.action.shortcuts, hint: words.hint)
            HStack(alignment: .top, spacing: 32) {
                VStack(alignment: .leading, spacing: 20) {
                    section(words.scrolling, [
                        ("j / k", words.scroll), ("⌃D / ⌃U", words.halfPage), ("⌃Y", words.lineUp), ("gg / G", words.ends),
                        ("⌃O / ⌃I", words.history),
                    ])
                    section(copy.sections.conversations, [
                        ("h, ⌘K", words.goTo), ("⌘[", copy.list.all), ("↑ / ↓ / ↩", words.choose), ("← / →", words.chooseAnswer),
                        ("/, ⌘F", words.find), ("n / N", words.nextMatch),
                    ])
                }
                VStack(alignment: .leading, spacing: 20) {
                    section(words.thisConversation, [
                        ("y / Y", words.copy), ("#", words.copyNumber), ("v", words.saveToVault), ("⌘E", words.export),
                        ("I", words.info), ("D", words.dropCaps), ("q, ⌘W", words.closeWindow),
                    ])
                    section(words.composer, [
                        ("i, ⌘L", words.write), ("1 / 2, ⌥1 / ⌥2", words.answer), ("↩", words.send), ("⇧↩", words.newLine),
                        ("⌥↩", words.nudge),
                    ])
                }
            }
            Button(copy.action.done, action: onClose)
                .buttonStyle(.borderedProminent)
                .prominentTint()
                .keyboardShortcut(.cancelAction)
                .frame(maxWidth: .infinity, alignment: .trailing)
        }
        .padding(24)
        .frame(width: 760)
        .glassEffect(.regular, in: .rect(cornerRadius: 18))
    }

    private func section(_ title: String, _ rows: [(keys: String, does: String)]) -> some View {
        Grid(alignment: .topLeading, horizontalSpacing: 12, verticalSpacing: 7) {
            Text(title).fontWeight(.semibold)
            ForEach(rows, id: \.keys) { row in
                GridRow {
                    Text(row.keys).foregroundStyle(.quiet).frame(width: 104, alignment: .leading)
                    Text(row.does).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }
}
