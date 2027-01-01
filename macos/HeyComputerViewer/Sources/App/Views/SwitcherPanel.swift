import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerShared

/// The conversations over what is open, to go to another one. In the window it grows out of the title, and it
/// opens alone over the apps (`SwitcherController`).
struct SwitcherPanel: View {
    static let radius: CGFloat = 32
    static let maxWidth: CGFloat = 760
    private static let field: CGFloat = 64, footer: CGFloat = 40, inset: CGFloat = 8

    let appState: AppState
    let picker: ConversationPicker
    /// It is lower if there is less, and ends after a whole row.
    let maxHeight: CGFloat
    let showAll: () -> Void

    @State private var ends: [CGFloat] = []

    var body: some View {
        let room = max(120, maxHeight - Self.field - Self.footer - 2)
        VStack(spacing: 0) {
            ConversationSearchField(appState: appState, picker: picker)
                .padding(.horizontal, 24)
                .frame(height: Self.field)
            Hairline()
            ScrollViewReader { scroller in
                ScrollView {
                    ConversationRows(appState: appState, picker: picker).padding(Self.inset)
                }
                .onChange(of: picker.selection) { _, row in
                    if picker.mover == .keys, let row { scroller.scrollTo(row) }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
            .frame(height: listHeight(in: room))
            .onPreferenceChange(RowEnds.self) { ends = $0 }
            Hairline()
            footer
        }
        .frame(maxWidth: Self.maxWidth)
        .clipShape(.rect(cornerRadius: Self.radius))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(appState.copy.list.all)
    }

    private func listHeight(in room: CGFloat) -> CGFloat {
        guard let last = ends.max() else { return room }
        if last + 2 * Self.inset <= room { return last + 2 * Self.inset }
        return (ends.filter { $0 + Self.inset <= room }.max() ?? room - Self.inset) + Self.inset
    }

    private var footer: some View {
        HStack(spacing: 8) {
            KeyChip(name: "↩")
            Text(appState.copy.action.open)
            Spacer()
            Button(appState.copy.list.all, action: showAll).buttonStyle(.plain)
        }
        .font(.system(size: 13, weight: .medium))
        .foregroundStyle(.quiet)
        .padding(.horizontal, 20)
        .frame(height: Self.footer)
    }
}

/// Glass with enough of the page below it to keep its words apart from those behind.
struct PaperGlass<Shape: SwiftUI.Shape>: ViewModifier {
    let shape: Shape
    let isDark: Bool
    @Environment(\.accessibilityReduceTransparency) private var isOpaque

    func body(content: Content) -> some View {
        content
            .background(.black.opacity(isDark ? 0.3 : 0), in: shape)
            .glassEffect(.regular, in: shape)
            .background(FlexokiPalette.paperBackground(isDark: isDark).opacity(isOpaque ? 1 : 0.7), in: shape)
    }
}
