//! Centralized GTK4 keyboard dispatcher for `hey-computer-viewer`.
//!
//! Implements the complete Linux keymap documented in `docs/VIEWER_SHORTCUTS.md`:
//! - Strict 5-step `Escape` chain via [`super::state::resolve_escape`] (never cancels running turns)
//! - Global `Ctrl+q` window close
//! - Input Mode shortcuts (Composer `Enter`/`Shift+Enter`/`Ctrl+Enter`/`Ctrl+Shift+Enter`/`Ctrl+g`,
//!   Memory `Ctrl+s`, `Ctrl+w` word-delete backward, Find `Enter`/`Shift+Enter`, Drawer search nav)
//! - Drawer Mode shortcuts (`p`, `s`, `m`, `i`, `/`, `j`/`k`/`Up`/`Down`/`Ctrl+n`/`Ctrl+p`, `Enter`, `q`)
//! - Normal Mode Vim navigation (`j`/`k`, `Ctrl+y`, `Ctrl+d`/`Ctrl+u`, `gg`/`G`, `Ctrl+o`/`Ctrl+i`,
//!   `/`/`Ctrl+f`, `n`/`N`, `i`/`c`, `y`/`Y`, `#`, `v`, `Ctrl+e`, `s`, `I`, `D`, `?`, `q`/`Ctrl+w`, `h`, `M`)

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::{gdk, glib, prelude::*};

use super::overlays::ModalKind;
use super::state::{DrawerTab, EscapeAction, EscapeContext, resolve_escape};

const GG_CHORD_TIMEOUT: Duration = Duration::from_millis(380);

/// Live query & command hooks connecting [`install_key_controller`] to the viewer controller.
pub struct KeyDispatcher {
    pub window: gtk4::ApplicationWindow,
    pub find_entry: gtk4::Entry,
    pub drawer_search_entry: gtk4::Entry,
    pub drawer_memory_view: gtk4::TextView,
    pub composer_view: gtk4::TextView,
    pub get_project_memory_view: Rc<dyn Fn() -> Option<(String, gtk4::TextView)>>,
    pub is_drawer_open: Rc<dyn Fn() -> bool>,
    pub drawer_tab: Rc<dyn Fn() -> DrawerTab>,
    pub is_find_open: Rc<dyn Fn() -> bool>,
    pub modal_kind: Rc<dyn Fn() -> ModalKind>,
    pub has_card_day_selected: Rc<dyn Fn() -> bool>,

    // Escape / window / overlays
    pub on_reset_card_day: Rc<dyn Fn()>,
    pub on_close_modal: Rc<dyn Fn()>,
    pub on_close_drawer: Rc<dyn Fn()>,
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
    pub on_toggle_drawer: Rc<dyn Fn()>,
    pub on_open_drawer_tab: Rc<dyn Fn(DrawerTab)>,

    // Drawer open navigation
    pub on_open_projects_overview: Rc<dyn Fn()>,
    pub on_open_schedules_overview: Rc<dyn Fn()>,
    pub on_drawer_move: Rc<dyn Fn(isize)>,
    pub on_drawer_activate: Rc<dyn Fn()>,

    // Composer & Memory input actions
    pub on_composer_send: Rc<dyn Fn()>,
    pub on_composer_steer: Rc<dyn Fn()>,
    pub on_composer_external_edit: Rc<dyn Fn()>,
    pub on_save_memory: Rc<dyn Fn()>,
    pub on_save_project_memory: Rc<dyn Fn(String, String)>,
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

        let focus = gtk4::prelude::GtkWindowExt::focus(&dispatcher.window);
        let find_focused = is_within_widget(focus.as_ref(), &dispatcher.find_entry);
        let drawer_search_focused =
            is_within_widget(focus.as_ref(), &dispatcher.drawer_search_entry);
        let drawer_memory_focused =
            is_within_widget(focus.as_ref(), &dispatcher.drawer_memory_view);
        let composer_focused = is_within_widget(focus.as_ref(), &dispatcher.composer_view);
        let project_mem_info = (dispatcher.get_project_memory_view)();
        let project_memory_focused = project_mem_info
            .as_ref()
            .is_some_and(|(_, tv)| is_within_widget(focus.as_ref(), tv));
        let input_focused = focus.as_ref().is_some_and(is_text_input_widget);

        // 2. Exact 5-step Escape chain (NEVER cancels active streams).
        if key == gdk::Key::Escape {
            last_g.set(None);
            let action = resolve_escape(EscapeContext {
                has_card_day_selected: (dispatcher.has_card_day_selected)(),
                input_focused,
                find_input_focused: find_focused,
                modal_or_popover_open: (dispatcher.modal_kind)() != ModalKind::None,
                drawer_open: (dispatcher.is_drawer_open)(),
                find_open: (dispatcher.is_find_open)(),
            });
            match action {
                EscapeAction::ResetCardDay => (dispatcher.on_reset_card_day)(),
                EscapeAction::BlurInput => {
                    gtk4::prelude::GtkWindowExt::set_focus(&dispatcher.window, gtk4::Widget::NONE);
                }
                EscapeAction::CloseModalOrPopover => (dispatcher.on_close_modal)(),
                EscapeAction::CloseDrawer => (dispatcher.on_close_drawer)(),
                EscapeAction::CloseFind => (dispatcher.on_close_find)(),
                EscapeAction::CloseWindow => (dispatcher.on_close_window)(),
            }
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

            // Drawer search input navigation
            if drawer_search_focused {
                if key == gdk::Key::Down || (ctrl_only && matches!(key, gdk::Key::n | gdk::Key::N))
                {
                    (dispatcher.on_drawer_move)(1);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Up || (ctrl_only && matches!(key, gdk::Key::p | gdk::Key::P)) {
                    (dispatcher.on_drawer_move)(-1);
                    return glib::Propagation::Stop;
                }
                if is_return_key(key) {
                    (dispatcher.on_drawer_activate)();
                    return glib::Propagation::Stop;
                }
            }

            // Memory editor Ctrl+S
            if drawer_memory_focused && ctrl_only && matches!(key, gdk::Key::s | gdk::Key::S) {
                (dispatcher.on_save_memory)();
                return glib::Propagation::Stop;
            }

            // Project Memory editor Ctrl+S
            if project_memory_focused
                && ctrl_only
                && matches!(key, gdk::Key::s | gdk::Key::S)
                && let Some((slug, tv)) = project_mem_info
            {
                let buf = tv.buffer();
                let content = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                (dispatcher.on_save_project_memory)(slug, content);
                return glib::Propagation::Stop;
            }

            // Composer shortcuts
            if composer_focused {
                if ctrl_only && matches!(key, gdk::Key::g | gdk::Key::G) {
                    (dispatcher.on_composer_external_edit)();
                    return glib::Propagation::Stop;
                }
                if is_return_key(key) {
                    if ctrl && shift && !alt && !super_mod {
                        (dispatcher.on_composer_steer)();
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

        // 5. Slide-Over Drawer open (not typing)
        if (dispatcher.is_drawer_open)() {
            last_g.set(None);
            if ctrl_only && matches!(key, gdk::Key::w | gdk::Key::W) {
                (dispatcher.on_close_window)();
                return glib::Propagation::Stop;
            }
            if ctrl_only && matches!(key, gdk::Key::f | gdk::Key::F) {
                if (dispatcher.drawer_tab)() != DrawerTab::Memory {
                    dispatcher.drawer_search_entry.grab_focus();
                }
                return glib::Propagation::Stop;
            }
            if ctrl_only && matches!(key, gdk::Key::n | gdk::Key::N) {
                (dispatcher.on_drawer_move)(1);
                return glib::Propagation::Stop;
            }
            if ctrl_only && matches!(key, gdk::Key::p | gdk::Key::P) {
                (dispatcher.on_drawer_move)(-1);
                return glib::Propagation::Stop;
            }
            if no_mods {
                let ch = key.to_unicode();
                match key {
                    gdk::Key::Down => {
                        (dispatcher.on_drawer_move)(1);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::Up => {
                        (dispatcher.on_drawer_move)(-1);
                        return glib::Propagation::Stop;
                    }
                    k if is_return_key(k) => {
                        (dispatcher.on_drawer_activate)();
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
                match ch {
                    Some('h') => {
                        (dispatcher.on_close_drawer)();
                        return glib::Propagation::Stop;
                    }
                    Some('q') => {
                        (dispatcher.on_close_drawer)();
                        return glib::Propagation::Stop;
                    }
                    Some('p') => {
                        if (dispatcher.drawer_tab)() == DrawerTab::Projects {
                            (dispatcher.on_close_drawer)();
                            (dispatcher.on_open_projects_overview)();
                        } else {
                            (dispatcher.on_open_drawer_tab)(DrawerTab::Projects);
                        }
                        return glib::Propagation::Stop;
                    }
                    Some('s') => {
                        if (dispatcher.drawer_tab)() == DrawerTab::Schedules {
                            (dispatcher.on_close_drawer)();
                            (dispatcher.on_open_schedules_overview)();
                        } else {
                            (dispatcher.on_open_drawer_tab)(DrawerTab::Schedules);
                        }
                        return glib::Propagation::Stop;
                    }
                    Some('m') => {
                        if (dispatcher.drawer_tab)() == DrawerTab::Memory {
                            dispatcher.drawer_memory_view.grab_focus();
                        } else {
                            (dispatcher.on_open_drawer_tab)(DrawerTab::Memory);
                        }
                        return glib::Propagation::Stop;
                    }
                    Some('i') => {
                        if (dispatcher.drawer_tab)() == DrawerTab::Memory {
                            dispatcher.drawer_memory_view.grab_focus();
                        } else {
                            (dispatcher.on_close_drawer)();
                            (dispatcher.on_focus_composer)();
                        }
                        return glib::Propagation::Stop;
                    }
                    Some('/') => {
                        if (dispatcher.drawer_tab)() != DrawerTab::Memory {
                            dispatcher.drawer_search_entry.grab_focus();
                        }
                        return glib::Propagation::Stop;
                    }
                    Some('j') => {
                        (dispatcher.on_drawer_move)(1);
                        return glib::Propagation::Stop;
                    }
                    Some('k') => {
                        (dispatcher.on_drawer_move)(-1);
                        return glib::Propagation::Stop;
                    }
                    Some('?') => {
                        (dispatcher.on_toggle_shortcuts)();
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }
            return glib::Propagation::Proceed;
        }

        // 6. Normal Mode (no input focused, modal closed, drawer closed)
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
                    (dispatcher.on_toggle_drawer)();
                    return glib::Propagation::Stop;
                }
                Some('M') => {
                    (dispatcher.on_open_drawer_tab)(DrawerTab::Memory);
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
