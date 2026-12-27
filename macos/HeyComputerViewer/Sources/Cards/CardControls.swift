import SwiftUI
import ViewerShared

/// Toggles, sliders and choices below each other, with their labels in one column.
struct InputsView: View {
    let inputs: [CardNode]

    var body: some View {
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 10) {
            ForEach(inputs.indices, id: \.self) { index in
                GridRow {
                    switch inputs[index] {
                    case .toggle(let toggle):
                        Text(toggle.label)
                        SwitchView(toggle: toggle).frame(maxWidth: .infinity, alignment: .trailing)
                    case .slider(let slider):
                        Text(slider.label)
                        SliderView(slider: slider)
                    case .choice(let choice):
                        Text(choice.label)
                        ChoiceView(choice: choice)
                    default: EmptyView()
                    }
                }
            }
        }
    }
}

struct SwitchView: View {
    let toggle: CardNode.Toggle
    /// Beside the name of what it switches, so that "On" says nothing new.
    var isInHeading = false
    @Environment(\.card) private var card

    var body: some View {
        let control = CardNode.toggle(toggle)
        HStack(spacing: 8) {
            if isInHeading, toggle.label != "On" { Text(toggle.label).cardMeta() }
            Toggle(toggle.label, isOn: Binding {
                card?.value(control) == .tick(true)
            } set: {
                card?.change(.tick($0), of: control)
            })
            .toggleStyle(.switch)
            .controlSize(.mini)
            .labelsHidden()
            .disabled(card?.canChange(control) != true)
        }
    }
}

struct SliderView: View {
    let slider: CardNode.Slider
    @Environment(\.card) private var card

    var body: some View {
        let control = CardNode.slider(slider)
        let level = if case .level(let level)? = card?.value(control) { level } else { slider.value }
        HStack(spacing: 10) {
            if slider.min < slider.max {
                // Without `step`, which would draw a mark for each.
                Slider(value: Binding {
                    Double(min(max(level, slider.min), slider.max))
                } set: {
                    card?.hold(.level(slider.nearest(to: $0)), of: control)
                }, in: Double(slider.min)...Double(slider.max)) {
                    Text(slider.label)
                } onEditingChanged: { isEditing in
                    if !isEditing { card?.run(control) }
                }
                .labelsHidden()
                .controlSize(.small)
                .disabled(card?.canChange(control) != true)
            }
            ZStack(alignment: .trailing) {
                Text(slider.text(slider.min)).hidden()
                Text(slider.text(slider.max)).hidden()
                Text(slider.text(level))
            }
            .cardMeta()
            .fixedSize()
        }
    }
}

struct ChoiceView: View {
    let choice: CardNode.Choice
    @Environment(\.card) private var card

    var body: some View {
        if (2...4).contains(choice.options.count) {
            ViewThatFits(in: .horizontal) {
                picker.pickerStyle(.segmented).fixedSize()
                picker.pickerStyle(.menu).tint(nil)
            }
        } else {
            picker.pickerStyle(.menu).tint(nil).fixedSize()
        }
    }

    private var picker: some View {
        let control = CardNode.choice(choice)
        return Picker(choice.label, selection: Binding<String?> {
            if case .text(let value)? = card?.value(control) { value } else { nil }
        } set: {
            if let value = $0 { card?.change(.text(value), of: control) }
        }) {
            ForEach(choice.options.indices, id: \.self) { index in
                Text(choice.options[index].label).tag(String?.some(choice.options[index].value))
            }
        }
        .labelsHidden()
        .disabled(card?.canChange(control) != true)
    }
}

struct ButtonsView: View {
    let buttons: [CardNode.Button]
    var isWrapping = true
    @Environment(\.card) private var card

    private var shown: [CardNode.Button] {
        buttons.filter { card?.access($0.action) != .hidden }
    }

    var body: some View {
        if !shown.isEmpty {
            if isWrapping {
                Flow(spacing: 8) { all }
            } else {
                HStack(spacing: 8) { all }
            }
        }
    }

    private var all: some View {
        ForEach(shown, id: \.name) { button in
            if button.name == card?.prominent {
                view(button).buttonStyle(.borderedProminent)
            } else if case .url? = button.action {
                // `.link` has the blue of the system, whatever the accent is.
                view(button).buttonStyle(.plain).foregroundStyle(.tint).pointerStyle(.link).padding(.trailing, 8)
            } else {
                // Without the accent, which would make each of them ask for attention.
                view(button).buttonStyle(.bordered).tint(nil)
            }
        }
    }

    private func view(_ button: CardNode.Button) -> some View {
        Button(role: button.tone == .bad ? .destructive : nil) {
            card?.run(.button(button))
        } label: {
            if card?.input.running.contains(button.name) == true {
                // As wide as before, so that the others stay in place.
                Text(button.label).hidden().overlay { ProgressView().controlSize(.mini) }
            } else if let symbol = button.icon?.symbol, !button.isPlainLink(card?.prominent) {
                Label(button.label, systemImage: symbol).labelIconToTitleSpacing(5)
            } else {
                Text(button.label)
            }
        }
        .disabled(card?.canRun(.button(button)) != true)
    }
}

private extension CardNode.Button {
    func isPlainLink(_ prominent: String?) -> Bool {
        if case .url? = action { name != prominent } else { false }
    }
}

struct FieldView: View {
    let field: CardNode.Field
    @Environment(\.card) private var card
    @FocusState private var isFocused: Bool
    @State private var isTyping = false

    var body: some View {
        let control = CardNode.field(field)
        let text = if case .text(let text)? = card?.value(control) { text } else { "" }
        HStack(spacing: 8) {
            TextField(field.label, text: Binding {
                text
            } set: {
                card?.hold(.text(CardNode.Field.text(from: $0)), of: control)
            }, prompt: Text(field.label))
            .textFieldStyle(.roundedBorder)
            .labelsHidden()
            .focused($isFocused)
            .disabled(card?.canChange(control) != true)
            .onSubmit {
                isTyping = true
                send(control, text)
            }
            // A locked field loses the cursor. Whoever adds one line often adds another.
            .onChange(of: card?.input.isLocked(control) == true) { _, isLocked in
                if !isLocked, isTyping {
                    isTyping = false
                    isFocused = true
                }
            }
            if field.action != nil, card?.access(field.action) != .hidden {
                Button(card?.copy.send ?? "") { send(control, text) }
                    .buttonStyle(.bordered).tint(nil)
                    .disabled(text.isEmpty || card?.canRun(control) != true)
            }
        }
    }

    private func send(_ control: CardNode, _ text: String) {
        if text.isEmpty { isTyping = false } else { card?.run(control) }
    }
}
