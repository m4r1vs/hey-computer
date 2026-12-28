import SwiftUI
import ViewerShared

/// One row: the label at its start, the control at its end.
struct InputView: View {
    let input: CardNode

    var body: some View {
        switch input {
        case .toggle(let toggle):
            HStack(spacing: 16) {
                Text(toggle.label)
                Spacer(minLength: 0)
                SwitchView(toggle: toggle)
            }
        case .slider(let slider):
            LabeledRow {
                Text(slider.label)
                SliderView(slider: slider)
            }
        case .stepper(let stepper):
            HStack(spacing: 16) {
                Text(stepper.label)
                Spacer(minLength: 0)
                StepperView(stepper: stepper)
            }
        case .choice(let choice): ChoiceView(choice: choice)
        case .field(let field): FieldView(field: field)
        default: EmptyView()
        }
    }
}

struct SwitchView: View {
    let toggle: CardNode.Toggle
    @Environment(\.card) private var card

    var body: some View {
        let control = CardNode.toggle(toggle)
        Toggle(toggle.label, isOn: Binding {
            card?.value(control) == .tick(true)
        } set: {
            card?.change(.tick($0), of: control)
        })
        .toggleStyle(.switch)
        .controlSize(.small)
        .labelsHidden()
        .disabled(card?.canChange(control) != true)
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
            // A unit can be long too.
            .lineLimit(1)
            .layoutPriority(1)
            // So that the sliders of a group end below each other, whatever their unit.
            .frame(minWidth: 48, alignment: .trailing)
        }
    }
}

struct ChoiceView: View {
    let choice: CardNode.Choice
    @Environment(\.card) private var card

    private var selection: Binding<String?> {
        let control = CardNode.choice(choice)
        return Binding {
            if case .text(let value)? = card?.value(control) { value } else { nil }
        } set: {
            // The segment that is chosen can be clicked again, which changes nothing.
            if let value = $0, card?.value(control) != .text(value) { card?.change(.text(value), of: control) }
        }
    }

    var body: some View {
        if (2...5).contains(choice.options.count) {
            ViewThatFits(in: .horizontal) {
                beside(segments(.regular).fixedSize())
                below(segments(.regular))
                below(segments(.small))
                beside(menu.fixedSize())
                below(UpTo { menu })
            }
        } else {
            ViewThatFits(in: .horizontal) {
                beside(menu.fixedSize())
                below(UpTo { menu })
            }
        }
    }

    private func segments(_ size: NSControl.ControlSize) -> some View {
        Segments(options: choice.options, selection: selection, isEnabled: isEnabled, size: size)
            .accessibilityLabel(choice.label)
    }

    private var menu: some View {
        Picker(choice.label, selection: selection) {
            ForEach(choice.options.indices, id: \.self) { index in
                Text(choice.options[index].label).tag(String?.some(choice.options[index].value))
            }
        }
        .pickerStyle(.menu)
        .buttonBorderShape(.capsule)
        .tint(nil)
        .labelsHidden()
        .disabled(!isEnabled)
    }

    private var isEnabled: Bool { card?.canChange(.choice(choice)) == true }

    // `ViewThatFits` goes by the width that a view would like. A long label would like
    // to be one line, but it can wrap, so only a part of that counts.

    /// Over the whole line.
    private func below(_ control: some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            UpTo(ideal: 0) { Text(choice.label) }
            control
        }
    }

    private func beside(_ control: some View) -> some View {
        HStack(spacing: 16) {
            UpTo(ideal: 200) { Text(choice.label) }.frame(maxWidth: .infinity, alignment: .leading)
            control
        }
    }
}

/// The segmented control of AppKit. That of SwiftUI makes all segments as wide as the
/// widest, and has no room for four words on a narrow card.
private struct Segments: NSViewRepresentable {
    let options: [CardNode.Option]
    let selection: Binding<String?>
    let isEnabled: Bool
    let size: NSControl.ControlSize

    @MainActor
    final class Coordinator: NSObject {
        var parent: Segments

        init(_ parent: Segments) { self.parent = parent }

        @objc func choose(_ control: NSSegmentedControl) {
            guard parent.options.indices.contains(control.selectedSegment) else { return }
            parent.selection.wrappedValue = parent.options[control.selectedSegment].value
            // The card may not have taken it.
            parent.show(in: control)
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSSegmentedControl {
        let control = NSSegmentedControl()
        control.trackingMode = .selectOne
        control.segmentDistribution = .fillProportionally
        control.borderShape = .capsule
        control.target = context.coordinator
        control.action = #selector(Coordinator.choose)
        return control
    }

    func updateNSView(_ control: NSSegmentedControl, context: Context) {
        context.coordinator.parent = self
        control.controlSize = size
        control.font = .systemFont(ofSize: NSFont.systemFontSize(for: size))
        if control.segmentCount != options.count { control.segmentCount = options.count }
        for (index, option) in options.enumerated() where control.label(forSegment: index) != option.label {
            control.setLabel(option.label, forSegment: index)
        }
        control.isEnabled = isEnabled
        control.selectedSegmentBezelColor = NSColor(ProminentTint.color(in: context.environment))
        show(in: control)
    }

    private func show(in control: NSSegmentedControl) {
        control.selectedSegment = options.firstIndex { $0.value == selection.wrappedValue } ?? -1
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSSegmentedControl, context: Context) -> CGSize? {
        let own = nsView.intrinsicContentSize
        return CGSize(width: max(own.width, proposal.width.map { $0.isFinite ? $0 : own.width } ?? own.width), height: own.height)
    }
}

struct ButtonsView: View {
    let buttons: [CardNode.Button]
    /// A list has them again in each row. In all of them, the accent would be the loudest thing on
    /// the card, so only the first of a row has it, and says for the others what they are.
    var areInRow = false
    @Environment(\.card) private var card

    private var shown: [CardNode.Button] {
        buttons.filter { card?.access($0.action) != .hidden }
    }

    var body: some View {
        if !shown.isEmpty {
            Flow(spacing: 20, lineSpacing: 10) {
                ForEach(shown, id: \.name) { button in
                    if button.name == card?.prominent {
                        view(button).buttonStyle(.borderedProminent).prominentTint()
                    } else {
                        view(button)
                            .pointerStyle(button.isLink ? .link : nil)
                            .wordButton(isQuiet: areInRow && button.name != shown.first?.name)
                    }
                }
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
            } else if let symbol = button.icon?.symbol, !(button.isLink && button.name != card?.prominent) {
                Label(button.label, systemImage: symbol).labelIconToTitleSpacing(5)
            } else {
                Text(button.label)
            }
        }
        // With a shape around it, it has one line, and on a narrow card a long one is cut.
        .help(button.label.count > 30 ? button.label : "")
        .buttonBorderShape(.capsule)
        .disabled(card?.canRun(.button(button)) != true)
    }
}

private extension CardNode.Button {
    var isLink: Bool { if case .url? = action { true } else { false } }
}

/// Only words, but as easy to hit as with a shape around them.
private struct WordButtonStyle: ButtonStyle {
    let isQuiet: Bool
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .fontWeight(.medium)
            .foregroundStyle(
                configuration.role == .destructive ? AnyShapeStyle(Color.failure.forWords)
                    : isQuiet ? AnyShapeStyle(.smallPrint) : AnyShapeStyle(.accentText)
            )
            .opacity(!isEnabled ? 0.45 : configuration.isPressed ? 0.6 : 1)
            .padding(room)
            .contentShape(.rect)
    }
}

private let room = EdgeInsets(top: 5, leading: 8, bottom: 5, trailing: 8)

private extension View {
    /// The room for the pointer is taken back out here: no click gets through outside of a button.
    func wordButton(isQuiet: Bool = false) -> some View {
        buttonStyle(WordButtonStyle(isQuiet: isQuiet))
            .padding(EdgeInsets(top: -room.top, leading: -room.leading, bottom: -room.bottom, trailing: -room.trailing))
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
        // A line to add things with is empty most of the time, and says itself what it takes.
        if field.action == nil {
            LabeledRow(minWidth: 460) {
                Text(field.label)
                input(control, text, prompt: Text(verbatim: ""))
            }
        } else {
            input(control, text, prompt: Text(field.label).foregroundStyle(.smallPrint))
        }
    }

    private func input(_ control: CardNode, _ text: String, prompt: Text) -> some View {
        HStack(spacing: 8) {
            TextField(field.label, text: Binding {
                text
            } set: {
                card?.hold(.text(CardNode.Field.text(from: $0)), of: control)
            }, prompt: prompt)
            .textFieldStyle(.plain)
            .labelsHidden()
            .focused($isFocused)
            .modifier(FieldShape(isFocused: $isFocused))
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
                    .wordButton()
                    .disabled(text.isEmpty || card?.canRun(control) != true)
            }
        }
    }

    private func send(_ control: CardNode, _ text: String) {
        if text.isEmpty { isTyping = false } else { card?.run(control) }
    }
}

/// The system has a capsule for a field only from macOS 27 on, and beside all the others a
/// box is the loudest thing on the card.
private struct FieldShape: ViewModifier {
    let isFocused: FocusState<Bool>.Binding
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        content
            .padding(.horizontal, 10)
            .frame(height: CardMetrics.controlHeight)
            .background {
                // The field itself is only as high as its words.
                Capsule().fill(.quaternary.opacity(contrast == .increased ? 0 : 0.6))
                    .contentShape(.capsule)
                    .onTapGesture { isFocused.wrappedValue = true }
                    .pointerStyle(.horizontalText)
                    .accessibilityHidden(true)
            }
            .overlay {
                if isFocused.wrappedValue {
                    Capsule().strokeBorder(.tint, lineWidth: 2).allowsHitTesting(false)
                } else if contrast == .increased {
                    Capsule().strokeBorder(.primary.opacity(0.5)).allowsHitTesting(false)
                }
            }
    }
}
