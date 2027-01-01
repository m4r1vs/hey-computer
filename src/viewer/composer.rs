//! The composer at the bottom of a conversation: the text, the profile it is
//! asked with, and the changes of cards that go along with it.

use std::rc::Rc;

use gtk4::prelude::*;
use hey_computer::copy;

use super::markdown_view::clear_box;

#[derive(Clone)]
pub struct ComposerCallbacks {
    pub on_send: Rc<dyn Fn()>,
    pub on_steer: Rc<dyn Fn()>,
    pub on_cycle_profile: Rc<dyn Fn()>,
    pub on_edit_external: Rc<dyn Fn()>,
    pub on_clear_card_changes: Rc<dyn Fn()>,
}

#[derive(Clone)]
pub struct ComposerWidgets {
    pub root: gtk4::Box,
    pub changes_box: gtk4::Box,
    pub changes_summary_btn: gtk4::Button,
    pub changes_detail_box: gtk4::Box,
    pub text_view: gtk4::TextView,
    pub placeholder_label: gtk4::Label,
    pub profile_btn: gtk4::Button,
    pub steer_btn: gtk4::Button,
    pub send_btn: gtk4::Button,
}

impl ComposerWidgets {
    pub fn build(callbacks: ComposerCallbacks) -> Self {
        let wrap = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["hc-composer-wrap"])
            .build();

        let dock = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .css_classes(["hc-composer-dock"])
            .build();

        // Unsent card changes chip (hidden when empty)
        let changes_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .visible(false)
            .css_classes(["hc-changes-chip"])
            .build();
        let changes_head = gtk4::Box::builder().spacing(6).build();
        let changes_summary_btn = gtk4::Button::builder()
            .label("")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .hexpand(true)
            .halign(gtk4::Align::Start)
            .build();
        let changes_clear_btn = gtk4::Button::builder()
            .label("×")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text(&copy::shared().card.changes_remove)
            .build();
        let changes_detail_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .visible(false)
            .build();
        {
            let details = changes_detail_box.clone();
            changes_summary_btn.connect_clicked(move |_| {
                details.set_visible(!details.is_visible());
            });
        }
        {
            let cb = Rc::clone(&callbacks.on_clear_card_changes);
            changes_clear_btn.connect_clicked(move |_| cb());
        }
        changes_head.append(&changes_summary_btn);
        changes_head.append(&changes_clear_btn);
        changes_box.append(&changes_head);
        changes_box.append(&changes_detail_box);
        dock.append(&changes_box);

        // Auto-growing TextView with placeholder overlay
        let input_overlay = gtk4::Overlay::new();
        let text_view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .accepts_tab(false)
            .top_margin(4)
            .bottom_margin(4)
            .left_margin(6)
            .right_margin(6)
            .css_classes(["hc-composer-input"])
            .build();
        let input_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(34)
            .max_content_height(150)
            .propagate_natural_height(true)
            .child(&text_view)
            .build();
        input_overlay.set_child(Some(&input_scroll));

        let placeholder_label = gtk4::Label::builder()
            .label(&copy::shared().ask.placeholder)
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Start)
            .margin_top(6)
            .margin_start(8)
            .can_target(false)
            .css_classes(["hc-meta-text"])
            .build();
        input_overlay.add_overlay(&placeholder_label);
        dock.append(&input_overlay);

        {
            let ph = placeholder_label.clone();
            text_view.buffer().connect_changed(move |buf| {
                let empty = buf.char_count() == 0;
                ph.set_visible(empty);
            });
        }

        // Bottom controls bar
        let controls = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();

        let profile_btn = gtk4::Button::builder()
            .label("auto")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Cycle profile (or prefix prompt with /fast, /deep, /carbon)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_cycle_profile);
            profile_btn.connect_clicked(move |_| cb());
        }

        let edit_btn = gtk4::Button::builder()
            .label("Edit")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Open prompt in external $EDITOR (Ctrl+G)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_edit_external);
            edit_btn.connect_clicked(move |_| cb());
        }

        let spacer = gtk4::Box::builder().hexpand(true).build();

        let steer_btn = gtk4::Button::builder()
            .label("Steer now")
            .css_classes(["hc-pill-btn", "hc-accent"])
            .focusable(false)
            .visible(false)
            .tooltip_text("Interrupt and steer the active stream (Ctrl+Shift+Enter)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_steer);
            steer_btn.connect_clicked(move |_| cb());
        }

        let send_btn = gtk4::Button::builder()
            .label("Send")
            .css_classes(["hc-pill-btn", "hc-primary-filled"])
            .focusable(false)
            .tooltip_text("Send prompt (Enter)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_send);
            send_btn.connect_clicked(move |_| cb());
        }

        controls.append(&profile_btn);
        controls.append(&edit_btn);
        controls.append(&spacer);
        controls.append(&steer_btn);
        controls.append(&send_btn);
        dock.append(&controls);

        wrap.append(&dock);

        Self {
            root: wrap,
            changes_box,
            changes_summary_btn,
            changes_detail_box,
            text_view,
            placeholder_label,
            profile_btn,
            steer_btn,
            send_btn,
        }
    }

    pub fn text(&self) -> String {
        let buf = self.text_view.buffer();
        buf.text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string()
    }

    pub fn set_text(&self, value: &str) {
        self.text_view.buffer().set_text(value);
        self.placeholder_label.set_visible(value.is_empty());
    }

    pub fn clear(&self) {
        self.set_text("");
    }

    pub fn focus_end(&self) {
        self.text_view.grab_focus();
        let buf = self.text_view.buffer();
        let end = buf.end_iter();
        buf.place_cursor(&end);
    }

    pub fn update_state(
        &self,
        profile: &str,
        is_streaming: bool,
        has_pending_question: bool,
        unsent_changes: &[(String, String)],
    ) {
        let shown_profile = if profile.trim().is_empty() {
            "auto"
        } else {
            profile
        };
        self.profile_btn.set_label(shown_profile);
        set_css_flag(&self.profile_btn, "hc-accent", shown_profile != "auto");

        self.steer_btn
            .set_visible(is_streaming && !has_pending_question);

        let c = copy::shared();
        if has_pending_question {
            self.placeholder_label.set_label(&c.turn.answer_hint);
            self.send_btn.set_label(&c.turn.send_answer);
        } else if is_streaming {
            self.placeholder_label.set_label(&c.ask.queue_placeholder);
            self.send_btn.set_label("Queue");
        } else {
            self.placeholder_label.set_label(&c.ask.placeholder);
            self.send_btn.set_label("Send");
        }

        if unsent_changes.is_empty() {
            self.changes_box.set_visible(false);
            self.changes_detail_box.set_visible(false);
            clear_box(&self.changes_detail_box);
        } else {
            let summary = if unsent_changes.len() == 1 {
                c.card.changes_chip_one.clone()
            } else {
                c.card
                    .changes_chip_many
                    .replace("{n}", &unsent_changes.len().to_string())
            };
            self.changes_summary_btn.set_label(&summary);
            clear_box(&self.changes_detail_box);
            for (title, line) in unsent_changes {
                self.changes_detail_box.append(
                    &gtk4::Label::builder()
                        .label(format!("• {title}: {line}"))
                        .xalign(0.0)
                        .wrap(true)
                        .css_classes(["hc-meta-text"])
                        .build(),
                );
            }
            self.changes_box.set_visible(true);
        }
    }
}

/// Parse an optional leading slash profile command (`/fast`, `/deep`, `/d`, `/carbon`,
/// `/c`, or `/<configured-profile>`) from composer text, returning `(profile, rest)`.
pub fn parse_composer_slash_prefix(
    raw: &str,
    available_profiles: &[String],
) -> (Option<String>, String) {
    let trimmed = raw.trim();
    let Some(after_slash) = trimmed.strip_prefix('/') else {
        return (None, trimmed.to_string());
    };
    let Some(ws_idx) = after_slash.find(char::is_whitespace) else {
        return (None, trimmed.to_string());
    };
    let cmd = after_slash[..ws_idx].to_ascii_lowercase();
    let rest = after_slash[ws_idx..].trim();
    if rest.is_empty() {
        return (None, trimmed.to_string());
    }
    let resolved = match cmd.as_str() {
        "fast" | "f" => Some("fast".to_string()),
        "deep" | "d" => Some("deep".to_string()),
        "carbon" | "c" => Some("carbon".to_string()),
        other => available_profiles
            .iter()
            .find(|p| p.eq_ignore_ascii_case(other))
            .cloned(),
    };
    match resolved {
        Some(profile) => (Some(profile), rest.to_string()),
        None => (None, trimmed.to_string()),
    }
}

fn set_css_flag(widget: &impl IsA<gtk4::Widget>, class: &str, enabled: bool) {
    if enabled {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slash_profile_prefixes_cleanly() {
        let profiles = vec![
            "fast".to_string(),
            "deep".to_string(),
            "carbon".to_string(),
            "research".to_string(),
        ];
        assert_eq!(
            parse_composer_slash_prefix("/fast summarize this", &profiles),
            (Some("fast".into()), "summarize this".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/d compare architectures", &profiles),
            (Some("deep".into()), "compare architectures".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/c deep dive", &profiles),
            (Some("carbon".into()), "deep dive".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/research check paper", &profiles),
            (Some("research".into()), "check paper".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/unknown hello", &profiles),
            (None, "/unknown hello".into())
        );
        assert_eq!(
            parse_composer_slash_prefix("/deep", &profiles),
            (None, "/deep".into())
        );
    }
}
