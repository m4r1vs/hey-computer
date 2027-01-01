//! Centralized GTK4 keyboard dispatcher for `hey-computer-viewer`.
//!
//! Implements the Linux column of `docs/VIEWER_SHORTCUTS.md`:
//! - `Escape` takes one layer after the other away ([`super::state::resolve_escape`]) and never
//!   stops a running answer
//! - `Ctrl+q` closes the window and `Ctrl+k` opens the switcher, wherever the focus is
//! - keys of the focused input: the composer, the search of a list, Find, and `Ctrl+w` in all
//! - keys of the lists: the switcher, and the page with all conversations
//! - everything else: the Vim keys of a conversation

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::{gdk, glib, prelude::*};

use super::overlays::ModalKind;
use super::state::{EscapeAction, EscapeContext, resolve_escape};

const GG_CHORD_TIMEOUT: Duration = Duration::from_millis(380);

/// Live query & command hooks connecting [`install_key_controller`] to the viewer controller.
pub struct KeyDispatcher {
    pub window: gtk4::ApplicationWindow,
    pub find_entry: gtk4::Entry,
    pub switcher_entry: gtk4::Text,
    pub list_entry: gtk4::Text,
    pub composer_view: gtk4::TextView,
    pub is_switcher_open: Rc<dyn Fn() -> bool>,
    /// The page with all conversations is shown.
    pub is_on_list: Rc<dyn Fn() -> bool>,
    pub has_way_back: Rc<dyn Fn() -> bool>,
    pub is_menu_open: Rc<dyn Fn() -> bool>,
    pub is_find_open: Rc<dyn Fn() -> bool>,
    pub modal_kind: Rc<dyn Fn() -> ModalKind>,
    pub has_card_day_selected: Rc<dyn Fn() -> bool>,

    // Escape / window / overlays
    pub on_reset_card_day: Rc<dyn Fn()>,
    pub on_close_modal: Rc<dyn Fn()>,
    pub on_close_menu: Rc<dyn Fn()>,
    pub on_close_switcher: Rc<dyn Fn()>,
    pub on_clear_list_search: Rc<dyn Fn()>,
    pub on_close_find: Rc<dyn Fn()>,
    pub on_close_window: Rc<dyn Fn()>,

    // Normal mode scrolling & jump list
    pub on_scroll_step: Rc<dyn Fn(f64)>,
    pub on_scroll_half_page: Rc<dyn Fn(bool)>,
    pub on_jump_top: Rc<dyn Fn()>,
    pub on_jump_bottom: Rc<dyn Fn()>,
    pub on_jump_back: Rc<dyn Fn()>,
    pub on_jump_forward: Rc<dyn Fn()>,

    // Search & Find
    pub on_open_find: Rc<dyn Fn()>,
    pub on_find_next: Rc<dyn Fn()>,
    pub on_find_prev: Rc<dyn Fn()>,

    // Normal mode actions
    pub on_focus_composer: Rc<dyn Fn()>,
    pub on_copy_selection_or_md: Rc<dyn Fn()>,
    pub on_copy_full_md: Rc<dyn Fn()>,
    pub on_copy_id: Rc<dyn Fn()>,
    pub on_save_vault: Rc<dyn Fn()>,
    pub on_open_export: Rc<dyn Fn()>,
    pub on_toggle_speak: Rc<dyn Fn()>,
    pub on_toggle_info: Rc<dyn Fn()>,
    pub on_toggle_drop_cap: Rc<dyn Fn()>,
    pub on_toggle_shortcuts: Rc<dyn Fn()>,

    // The switcher, and the list that is shown
    pub on_toggle_switcher: Rc<dyn Fn()>,
    pub on_open_list: Rc<dyn Fn()>,
    pub on_list_move: Rc<dyn Fn(isize)>,
    /// To another answer of a question. False if there is none to choose.
    pub on_list_answer: Rc<dyn Fn(isize) -> bool>,
    pub on_list_activate: Rc<dyn Fn()>,

    // Composer
    pub on_composer_send: Rc<dyn Fn()>,
    pub on_composer_nudge: Rc<dyn Fn()>,
    pub on_composer_external_edit: Rc<dyn Fn()>,
    /// Presses a button of the question that is open, yes or no. False if there is none.
    pub on_answer: Rc<dyn Fn(bool) -> bool>,
}

/// Attach the Capture-phase `EventControllerKey` onto `dispatcher.window`.
pub fn install_key_controller(dispatcher: Rc<KeyDispatcher>) {
    let controller = gtk4::EventControllerKey::new();
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let last_g: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

    let window = dispatcher.window.clone();
    controller.connect_key_pressed(move |_ctrl, key, _keycode, mods| {
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = mods.contains(gdk::ModifierType::ALT_MASK);
        let super_mod = mods.contains(gdk::ModifierType::SUPER_MASK);
        let ctrl_only = ctrl && !alt && !super_mod && !shift;
        let no_mods = !ctrl && !alt && !super_mod;

        // 1. Ctrl+q ALWAYS closes the window.
        if ctrl && !alt && !super_mod && matches!(key, gdk::Key::q | gdk::Key::Q) {
            last_g.set(None);
            (dispatcher.on_close_window)();
            return glib::Propagation::Stop;
        }

        let modal_open = (dispatcher.modal_kind)() != ModalKind::None;
        if ctrl_only && !modal_open && matches!(key, gdk::Key::k | gdk::Key::K) {
            last_g.set(None);
            if (dispatcher.is_on_list)() && !(dispatcher.is_switcher_open)() {
                dispatcher.list_entry.grab_focus();
            } else {
                (dispatcher.on_toggle_switcher)();
            }
            return glib::Propagation::Stop;
        }

        let focus = gtk4::prelude::GtkWindowExt::focus(&dispatcher.window);
        let find_focused = is_within_widget(focus.as_ref(), &dispatcher.find_entry);
        let switcher_open = (dispatcher.is_switcher_open)();
        let list_focused = is_within_widget(focus.as_ref(), &dispatcher.list_entry);
        let composer_focused = is_within_widget(focus.as_ref(), &dispatcher.composer_view);
        let input_focused = focus.as_ref().is_some_and(is_text_input_widget);

        // 2. Escape (never stops a running answer).
        if key == gdk::Key::Escape {
            last_g.set(None);
            let action = resolve_escape(EscapeContext {
                has_card_day_selected: (dispatcher.has_card_day_selected)(),
                input_focused,
                find_input_focused: find_focused,
                list_search_focused: list_focused,
                modal_or_popover_open: modal_open || (dispatcher.is_menu_open)(),
                switcher_open,
                find_open: (dispatcher.is_find_open)(),
                way_back: (dispatcher.is_on_list)() && (dispatcher.has_way_back)(),
            });
            match action {
                EscapeAction::ResetCardDay => (dispatcher.on_reset_card_day)(),
                EscapeAction::BlurInput => {
                    gtk4::prelude::GtkWindowExt::set_focus(&dispatcher.window, gtk4::Widget::NONE);
                }
                EscapeAction::ClearListSearch => (dispatcher.on_clear_list_search)(),
                EscapeAction::CloseModalOrPopover => {
                    (dispatcher.on_close_menu)();
                    (dispatcher.on_close_modal)();
                }
                EscapeAction::CloseSwitcher => (dispatcher.on_close_switcher)(),
                EscapeAction::BackToConversation => (dispatcher.on_jump_back)(),
                EscapeAction::CloseFind => (dispatcher.on_close_find)(),
                EscapeAction::CloseWindow => (dispatcher.on_close_window)(),
            }
            return glib::Propagation::Stop;
        }

        // The buttons of a question: with Alt also while something is typed
        let answer = match key.to_unicode() {
            Some('1') => Some(true),
            Some('2') => Some(false),
            _ => None,
        };
        if let Some(yes) = answer
            && !ctrl
            && !super_mod
            && (alt || !input_focused)
            && !modal_open
            && !switcher_open
            && !(dispatcher.is_on_list)()
            && (dispatcher.on_answer)(yes)
        {
            last_g.set(None);
            return glib::Propagation::Stop;
        }

        // 3. Input Mode (any Entry / TextView / card Field has focus).
        if input_focused {
            last_g.set(None);

            // Ctrl+w deletes a word backward inside text inputs (matches docs/VIEWER_SHORTCUTS.md).
            if ctrl_only && matches!(key, gdk::Key::w | gdk::Key::W) {
                if let Some(ref w) = focus
                    && delete_word_backward(w)
                {
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }

            // Find input navigation
            if find_focused && is_return_key(key) {
                if shift {
                    (dispatcher.on_find_prev)();
                } else {
                    (dispatcher.on_find_next)();
                }
                return glib::Propagation::Stop;
            }

            // The search of the switcher and of the page with all conversations
            if switcher_open || list_focused {
                let next = key == gdk::Key::Down
                    || (ctrl_only && matches!(key, gdk::Key::n | gdk::Key::N | gdk::Key::j));
                let back =
                    key == gdk::Key::Up || (ctrl_only && matches!(key, gdk::Key::p | gdk::Key::P));
                if next || back {
                    (dispatcher.on_list_move)(if next { 1 } else { -1 });
                    return glib::Propagation::Stop;
                }
                let entry = if switcher_open {
                    &dispatcher.switcher_entry
                } else {
                    &dispatcher.list_entry
                };
                let side = match key {
                    gdk::Key::Right => 1,
                    gdk::Key::Left => -1,
                    _ => 0,
                };
                // In text these move the cursor
                if side != 0
                    && no_mods
                    && entry.text().is_empty()
                    && (dispatcher.on_list_answer)(side)
                {
                    return glib::Propagation::Stop;
                }
                if is_return_key(key) {
                    (dispatcher.on_list_activate)();
                    return glib::Propagation::Stop;
                }
            }

            // Composer shortcuts
            if composer_focused {
                if ctrl_only && matches!(key, gdk::Key::g | gdk::Key::G) {
                    (dispatcher.on_composer_external_edit)();
                    return glib::Propagation::Stop;
                }
                if is_return_key(key) {
                    if ctrl && shift && !alt && !super_mod {
                        (dispatcher.on_composer_nudge)();
                        return glib::Propagation::Stop;
                    }
                    if (shift || ctrl) && !alt && !super_mod {
                        dispatcher.composer_view.buffer().insert_at_cursor("\n");
                        return glib::Propagation::Stop;
                    }
                    if no_mods && !shift {
                        (dispatcher.on_composer_send)();
                        return glib::Propagation::Stop;
                    }
                }
            }

            return glib::Propagation::Proceed;
        }

        // 4. Modal overlay open (non-input focus)
        let active_modal = (dispatcher.modal_kind)();
        if active_modal != ModalKind::None {
            last_g.set(None);
            let is_shortcuts_toggle = active_modal == ModalKind::Shortcuts
                && (key == gdk::Key::question || key.to_unicode() == Some('?'));
            let is_quit_modal = !shift && matches!(key, gdk::Key::q);
            if no_mods && (is_shortcuts_toggle || is_quit_modal) {
                (dispatcher.on_close_modal)();
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }

        // 5. The switcher without the focus in its field, as after a click
        if switcher_open {
            dispatcher.switcher_entry.grab_focus_without_selecting();
            return glib::Propagation::Proceed;
        }

        // 6. All conversations
        if (dispatcher.is_on_list)() {
            last_g.set(None);
            let ch = key.to_unicode().filter(|_| no_mods);
            let next = key == gdk::Key::Down
                || ch == Some('j')
                || (ctrl_only && matches!(key, gdk::Key::n | gdk::Key::j));
            let back = key == gdk::Key::Up || ch == Some('k') || (ctrl_only && key == gdk::Key::p);
            if next || back {
                (dispatcher.on_list_move)(if next { 1 } else { -1 });
                return glib::Propagation::Stop;
            }
            if no_mods && is_return_key(key) {
                (dispatcher.on_list_activate)();
                return glib::Propagation::Stop;
            }
            let side = match key {
                gdk::Key::Right => 1,
                gdk::Key::Left => -1,
                _ => 0,
            };
            if side != 0 && no_mods && (dispatcher.on_list_answer)(side) {
                return glib::Propagation::Stop;
            }
            match ch {
                Some('/' | 'i') => {
                    dispatcher.list_entry.grab_focus();
                }
                Some('h') => (dispatcher.on_toggle_switcher)(),
                Some('?') => (dispatcher.on_toggle_shortcuts)(),
                Some('q') => (dispatcher.on_close_window)(),
                _ if ctrl_only && matches!(key, gdk::Key::f) => {
                    dispatcher.list_entry.grab_focus();
                }
                _ if ctrl_only && matches!(key, gdk::Key::w) => (dispatcher.on_close_window)(),
                _ if ctrl_only && matches!(key, gdk::Key::o) => (dispatcher.on_jump_back)(),
                _ if ctrl_only && matches!(key, gdk::Key::i) => (dispatcher.on_jump_forward)(),
                _ => return glib::Propagation::Proceed,
            }
            return glib::Propagation::Stop;
        }

        // 7. A conversation, without the focus in an input
        if ctrl_only {
            last_g.set(None);
            match key {
                gdk::Key::y | gdk::Key::Y => {
                    (dispatcher.on_scroll_step)(-36.0);
                    return glib::Propagation::Stop;
                }
                gdk::Key::d | gdk::Key::D => {
                    (dispatcher.on_scroll_half_page)(true);
                    return glib::Propagation::Stop;
                }
                gdk::Key::u | gdk::Key::U => {
                    (dispatcher.on_scroll_half_page)(false);
                    return glib::Propagation::Stop;
                }
                gdk::Key::o | gdk::Key::O => {
                    (dispatcher.on_jump_back)();
                    return glib::Propagation::Stop;
                }
                gdk::Key::i | gdk::Key::I => {
                    (dispatcher.on_jump_forward)();
                    return glib::Propagation::Stop;
                }
                gdk::Key::f | gdk::Key::F => {
                    (dispatcher.on_open_find)();
                    return glib::Propagation::Stop;
                }
                gdk::Key::e | gdk::Key::E => {
                    (dispatcher.on_open_export)();
                    return glib::Propagation::Stop;
                }
                gdk::Key::w | gdk::Key::W => {
                    (dispatcher.on_close_window)();
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            }
        }

        if no_mods {
            let ch = key.to_unicode();
            if ch == Some('g') {
                let now = Instant::now();
                if last_g
                    .get()
                    .is_some_and(|prev| now.duration_since(prev) <= GG_CHORD_TIMEOUT)
                {
                    last_g.set(None);
                    (dispatcher.on_jump_top)();
                } else {
                    last_g.set(Some(now));
                }
                return glib::Propagation::Stop;
            }
            last_g.set(None);

            match ch {
                Some('G') => {
                    (dispatcher.on_jump_bottom)();
                    return glib::Propagation::Stop;
                }
                Some('j') => {
                    (dispatcher.on_scroll_step)(64.0);
                    return glib::Propagation::Stop;
                }
                Some('k') => {
                    (dispatcher.on_scroll_step)(-64.0);
                    return glib::Propagation::Stop;
                }
                Some('/') => {
                    (dispatcher.on_open_find)();
                    return glib::Propagation::Stop;
                }
                Some('n') => {
                    (dispatcher.on_find_next)();
                    return glib::Propagation::Stop;
                }
                Some('N') => {
                    (dispatcher.on_find_prev)();
                    return glib::Propagation::Stop;
                }
                Some('i') | Some('c') => {
                    (dispatcher.on_focus_composer)();
                    return glib::Propagation::Stop;
                }
                Some('y') => {
                    (dispatcher.on_copy_selection_or_md)();
                    return glib::Propagation::Stop;
                }
                Some('Y') => {
                    (dispatcher.on_copy_full_md)();
                    return glib::Propagation::Stop;
                }
                Some('#') => {
                    (dispatcher.on_copy_id)();
                    return glib::Propagation::Stop;
                }
                Some('v') => {
                    (dispatcher.on_save_vault)();
                    return glib::Propagation::Stop;
                }
                Some('s') => {
                    (dispatcher.on_toggle_speak)();
                    return glib::Propagation::Stop;
                }
                Some('I') => {
                    (dispatcher.on_toggle_info)();
                    return glib::Propagation::Stop;
                }
                Some('D') => {
                    (dispatcher.on_toggle_drop_cap)();
                    return glib::Propagation::Stop;
                }
                Some('?') => {
                    (dispatcher.on_toggle_shortcuts)();
                    return glib::Propagation::Stop;
                }
                Some('q') => {
                    (dispatcher.on_close_window)();
                    return glib::Propagation::Stop;
                }
                Some('h') => {
                    (dispatcher.on_toggle_switcher)();
                    return glib::Propagation::Stop;
                }
                Some('H') => {
                    (dispatcher.on_open_list)();
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
        } else {
            last_g.set(None);
        }

        glib::Propagation::Proceed
    });

    window.add_controller(controller);
}

fn is_return_key(key: gdk::Key) -> bool {
    matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
}

fn is_within_widget(focus: Option<&gtk4::Widget>, target: &impl IsA<gtk4::Widget>) -> bool {
    let Some(w) = focus else {
        return false;
    };
    let t = target.as_ref();
    w == t || w.is_ancestor(t)
}

fn is_text_input_widget(w: &gtk4::Widget) -> bool {
    w.is::<gtk4::TextView>()
        || w.is::<gtk4::Entry>()
        || w.is::<gtk4::Text>()
        || w.ancestor(gtk4::Entry::static_type()).is_some()
        || w.ancestor(gtk4::TextView::static_type()).is_some()
}

/// Delete one word backward before the cursor inside a focused `TextView` or `Editable` (`Ctrl+w`).
fn delete_word_backward(focus: &gtk4::Widget) -> bool {
    if let Some(tv) = focus.downcast_ref::<gtk4::TextView>().cloned().or_else(|| {
        focus
            .ancestor(gtk4::TextView::static_type())
            .and_then(|a| a.downcast::<gtk4::TextView>().ok())
    }) {
        if !tv.is_editable() {
            return false;
        }
        let buf = tv.buffer();
        let insert_mark = buf.get_insert();
        let mut end = buf.iter_at_mark(&insert_mark);
        let mut start = end;
        while start.backward_char() && start.char().is_whitespace() {}
        if !start.char().is_whitespace() {
            while start.backward_char() {
                if start.char().is_whitespace() {
                    start.forward_char();
                    break;
                }
            }
        }
        if start.offset() < end.offset() {
            buf.delete(&mut start, &mut end);
        }
        return true;
    }

    if let Some(entry) = focus.downcast_ref::<gtk4::Entry>().cloned().or_else(|| {
        focus
            .ancestor(gtk4::Entry::static_type())
            .and_then(|a| a.downcast::<gtk4::Entry>().ok())
    }) {
        let pos = entry.position().max(0) as usize;
        let text = entry.text();
        let chars: Vec<char> = text.chars().collect();
        let mut cut = pos.min(chars.len());
        while cut > 0 && chars[cut - 1].is_whitespace() {
            cut -= 1;
        }
        while cut > 0 && !chars[cut - 1].is_whitespace() {
            cut -= 1;
        }
        if cut < pos {
            entry.delete_text(cut as i32, pos as i32);
            entry.set_position(cut as i32);
        }
        return true;
    }

    false
}
