import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerShared

/// The forms in which a conversation can be kept. The keys of the same numbers are in `WindowView`.
struct ExportSheetView: View {
    let title: String
    let copy: SharedCopy
    let onSelectFormat: (String) -> Void
    let onClose: () -> Void

    var body: some View {
        let words = copy.exportSheet
        let forms = [("md", words.markdown), ("txt", words.plainText), ("html", words.webPage)]
        VStack(alignment: .leading, spacing: 14) {
            SheetHead(title: copy.action.export, hint: words.hint)
            Text(title).fontWeight(.medium).lineLimit(1)
            VStack(spacing: 8) {
                ForEach(forms.indices, id: \.self) { index in
                    Button { onSelectFormat(forms[index].0) } label: {
                        HStack {
                            Text(forms[index].1)
                            Spacer()
                            KeyChip(name: "\(index + 1)")
                        }
                        .padding(.vertical, 4)
                    }
                    .quietButton()
                    .controlSize(.large)
                }
            }
            Button(copy.action.cancel, action: onClose)
                .quietButton()
                .keyboardShortcut(.cancelAction)
                .frame(maxWidth: .infinity, alignment: .trailing)
        }
        .padding(20)
        .frame(width: 380)
        .glassEffect(.regular, in: .rect(cornerRadius: 18))
    }
}

struct SheetHead: View {
    let title: String
    let hint: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.system(size: 17, weight: .semibold))
            Text(hint).foregroundStyle(.quiet).fixedSize(horizontal: false, vertical: true)
        }
    }
}
