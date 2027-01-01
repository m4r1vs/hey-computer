import SwiftUI
import ViewerCards
import ViewerShared

/// All conversations, which is what the window shows while none is open.
struct ConversationListPage: View {
    static let maxWidth: CGFloat = 760
    let appState: AppState
    /// Below the title.
    let topInset: CGFloat

    private var picker: ConversationPicker { appState.library }

    var body: some View {
        VStack(spacing: 0) {
            ConversationSearchField(appState: appState, picker: picker, size: 15)
                .padding(.horizontal, 16)
                .frame(height: 40)
                .background(.primary.opacity(0.06), in: .rect(cornerRadius: 20))
                .frame(maxWidth: Self.maxWidth)
                .padding(.horizontal, 20)
                .padding(.top, topInset)
            ScrollViewReader { scroller in
                ScrollView {
                    ConversationRows(appState: appState, picker: picker, hasHeadings: true)
                        .frame(maxWidth: Self.maxWidth)
                        .padding(.horizontal, 20)
                        .padding(.vertical, 16)
                        .frame(maxWidth: .infinity)
                }
                .onChange(of: picker.selection) { _, row in
                    if picker.mover == .keys, let row { scroller.scrollTo(row) }
                }
            }
            // What scrolls out does not end at a line.
            .mask {
                VStack(spacing: 0) {
                    LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom).frame(height: 16)
                    Color.black
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(appState.copy.list.all)
    }
}
