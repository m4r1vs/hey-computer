//! Floating overlays for `hey-computer-viewer`:
//!
//! - Top-right Find pill (`.hc-find-pill`)
//! - Centered Modal cards (`.hc-modal-card` over `.hc-scrim`):
//!   - Export popover/sheet (`Ctrl+E`, `.md` / `.html` / `.txt` ONLY — no PDF)
//!   - Vault / Skill template safe-preview modal
//!   - 2-column Linux Keyboard Shortcuts cheatsheet (`?`)
//! - Bottom-right Toast stack (auto-dismiss snackbars & 8.5s Export action toasts)

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk4::{glib, pango, prelude::*};
use hey_computer::render::{ExportFormat, ExportScope};

use super::markdown_view::clear_box;

/* --------------------------------------------------------------------------
Floating Find Pill
-------------------------------------------------------------------------- */

#[derive(Clone)]
pub struct FindCallbacks {
    pub on_query_changed: Rc<dyn Fn(String)>,
    pub on_next: Rc<dyn Fn()>,
    pub on_prev: Rc<dyn Fn()>,
    pub on_close: Rc<dyn Fn()>,
}

#[derive(Clone)]
pub struct FindPillWidgets {
    pub root: gtk4::Box,
    pub entry: gtk4::Entry,
    pub status_label: gtk4::Label,
    suppress_signal: Rc<Cell<bool>>,
}

impl FindPillWidgets {
    pub fn build(callbacks: FindCallbacks) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Start)
            .visible(false)
            .css_classes(["hc-find-pill"])
            .build();

        let slash = gtk4::Label::builder()
            .label("/")
            .css_classes(["hc-keycap"])
            .build();
        let entry = gtk4::Entry::builder()
            .placeholder_text("Find in page…")
            .width_chars(22)
            .build();
        let status_label = gtk4::Label::builder()
            .label("")
            .css_classes(["hc-meta-text"])
            .build();

        let prev_btn = gtk4::Button::builder()
            .label("‹")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Previous match (N)")
            .build();
        let next_btn = gtk4::Button::builder()
            .label("›")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Next match (n)")
            .build();
        let close_btn = gtk4::Button::builder()
            .label("×")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Close Find (Esc)")
            .build();

        let suppress_signal = Rc::new(Cell::new(false));
        {
            let suppress = Rc::clone(&suppress_signal);
            let on_changed = Rc::clone(&callbacks.on_query_changed);
            entry.connect_changed(move |e| {
                if suppress.get() {
                    return;
                }
                on_changed(e.text().to_string());
            });
        }
        {
            let cb = Rc::clone(&callbacks.on_prev);
            prev_btn.connect_clicked(move |_| cb());
        }
        {
            let cb = Rc::clone(&callbacks.on_next);
            next_btn.connect_clicked(move |_| cb());
        }
        {
            let cb = Rc::clone(&callbacks.on_close);
            close_btn.connect_clicked(move |_| cb());
        }

        root.append(&slash);
        root.append(&entry);
        root.append(&status_label);
        root.append(&prev_btn);
        root.append(&next_btn);
        root.append(&close_btn);

        Self {
            root,
            entry,
            status_label,
            suppress_signal,
        }
    }

    pub fn open(&self, initial_query: Option<&str>) {
        self.root.set_visible(true);
        if let Some(q) = initial_query {
            self.suppress_signal.set(true);
            self.entry.set_text(q);
            self.suppress_signal.set(false);
        }
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    pub fn close(&self) {
        self.suppress_signal.set(true);
        self.entry.set_text("");
        self.suppress_signal.set(false);
        self.status_label.set_label("");
        self.root.set_visible(false);
    }

    pub fn set_status(&self, text: &str) {
        self.status_label.set_label(text);
    }
}

/* --------------------------------------------------------------------------
Modal Overlay (Export, Vault/Skill Preview, Shortcuts Cheatsheet)
-------------------------------------------------------------------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalKind {
    None,
    Export,
    Preview,
    Shortcuts,
}

#[derive(Clone)]
pub struct ModalOverlayWidgets {
    pub scrim: gtk4::Box,
    pub card_holder: gtk4::Box,
    kind: Rc<Cell<ModalKind>>,
}

impl ModalOverlayWidgets {
    pub fn build() -> Self {
        let scrim = gtk4::Box::builder()
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .css_classes(["hc-scrim"])
            .build();

        let card_holder = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .visible(false)
            .build();

        let kind = Rc::new(Cell::new(ModalKind::None));
        let widgets = Self {
            scrim,
            card_holder,
            kind,
        };

        let click = gtk4::GestureClick::new();
        let w_close = widgets.clone();
        click.connect_released(move |_, _, _, _| {
            w_close.close();
        });
        widgets.scrim.add_controller(click);

        widgets
    }

    pub fn active_kind(&self) -> ModalKind {
        self.kind.get()
    }

    pub fn close(&self) {
        clear_box(&self.card_holder);
        self.card_holder.set_visible(false);
        self.scrim.set_visible(false);
        self.kind.set(ModalKind::None);
    }

    /// Show the `Ctrl+E` Export modal offering `.md`, `.html`, and `.txt` (no PDF).
    pub fn show_export(
        &self,
        initial_scope: ExportScope,
        turn_count: usize,
        on_export: Rc<dyn Fn(ExportFormat, ExportScope)>,
    ) {
        clear_box(&self.card_holder);

        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(14)
            .width_request(440)
            .css_classes(["hc-modal-card"])
            .build();

        let head = gtk4::Box::builder().spacing(8).build();
        let title_col = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        title_col.append(
            &gtk4::Label::builder()
                .label("Export Answer")
                .xalign(0.0)
                .css_classes(["hc-card-title"])
                .build(),
        );
        title_col.append(
            &gtk4::Label::builder()
                .label("Saves collision-safe files to ~/Downloads")
                .xalign(0.0)
                .css_classes(["hc-card-subtitle"])
                .build(),
        );
        let close_btn = gtk4::Button::builder()
            .label("×")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .build();
        {
            let this = self.clone();
            close_btn.connect_clicked(move |_| this.close());
        }
        head.append(&title_col);
        head.append(&close_btn);
        card.append(&head);

        // Scope toggle: Current turn vs Full thread (N)
        let scope_cell = Rc::new(Cell::new(if turn_count <= 1 {
            ExportScope::Current
        } else {
            initial_scope
        }));
        let scope_row = gtk4::Box::builder().spacing(8).build();
        let current_btn = gtk4::Button::builder()
            .label("Current turn")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .hexpand(true)
            .build();
        let thread_btn = gtk4::Button::builder()
            .label(format!("Full thread ({turn_count})"))
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .hexpand(true)
            .sensitive(turn_count > 1)
            .build();

        let sync_scope_style = {
            let cur = current_btn.clone();
            let thr = thread_btn.clone();
            move |scope: ExportScope| {
                if scope == ExportScope::Current {
                    cur.add_css_class("hc-accent");
                    thr.remove_css_class("hc-accent");
                } else {
                    cur.remove_css_class("hc-accent");
                    thr.add_css_class("hc-accent");
                }
            }
        };
        sync_scope_style(scope_cell.get());
        {
            let sc = Rc::clone(&scope_cell);
            let sync = sync_scope_style.clone();
            current_btn.connect_clicked(move |_| {
                sc.set(ExportScope::Current);
                sync(ExportScope::Current);
            });
        }
        {
            let sc = Rc::clone(&scope_cell);
            let sync = sync_scope_style;
            thread_btn.connect_clicked(move |_| {
                sc.set(ExportScope::Thread);
                sync(ExportScope::Thread);
            });
        }
        scope_row.append(&current_btn);
        scope_row.append(&thread_btn);
        card.append(&scope_row);

        // Strictly 3 format buttons: .md, .html, .txt (NO PDF)
        let fmt_row = gtk4::Box::builder().spacing(8).build();
        for (fmt, label) in [
            (ExportFormat::Markdown, ".md · Markdown"),
            (ExportFormat::Html, ".html · Standalone"),
            (ExportFormat::Text, ".txt · Plain Text"),
        ] {
            let btn = gtk4::Button::builder()
                .label(label)
                .css_classes(["hc-pill-btn", "hc-primary-filled"])
                .focusable(false)
                .hexpand(true)
                .build();
            let cb = Rc::clone(&on_export);
            let sc = Rc::clone(&scope_cell);
            let this = self.clone();
            btn.connect_clicked(move |_| {
                let scope = sc.get();
                this.close();
                cb(fmt, scope);
            });
            fmt_row.append(&btn);
        }
        card.append(&fmt_row);

        self.present_card(card, ModalKind::Export);
    }

    /// Show a Vault or Skill Template safe-preview modal with Copy + Close.
    pub fn show_preview(
        &self,
        title: &str,
        status_note: &str,
        preview_text: &str,
        on_copy: Rc<dyn Fn(String)>,
    ) {
        clear_box(&self.card_holder);

        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .width_request(620)
            .css_classes(["hc-modal-card"])
            .build();

        card.append(
            &gtk4::Label::builder()
                .label(title)
                .xalign(0.0)
                .css_classes(["hc-card-title"])
                .build(),
        );
        if !status_note.trim().is_empty() {
            card.append(
                &gtk4::Label::builder()
                    .label(status_note)
                    .xalign(0.0)
                    .wrap(true)
                    .css_classes(["hc-card-subtitle"])
                    .build(),
            );
        }

        let tv = gtk4::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .wrap_mode(gtk4::WrapMode::WordChar)
            .top_margin(10)
            .bottom_margin(10)
            .left_margin(12)
            .right_margin(12)
            .css_classes(["hc-memory-editor"])
            .build();
        tv.buffer().set_text(preview_text);
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .min_content_height(180)
            .max_content_height(420)
            .propagate_natural_height(true)
            .child(&tv)
            .build();
        card.append(&scroll);

        let actions = gtk4::Box::builder()
            .spacing(8)
            .halign(gtk4::Align::End)
            .build();
        let copy_btn = gtk4::Button::builder()
            .label("Copy")
            .css_classes(["hc-pill-btn", "hc-primary-filled"])
            .focusable(false)
            .build();
        {
            let text = preview_text.to_string();
            copy_btn.connect_clicked(move |_| on_copy(text.clone()));
        }
        let close_btn = gtk4::Button::builder()
            .label("Close")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .build();
        {
            let this = self.clone();
            close_btn.connect_clicked(move |_| this.close());
        }
        actions.append(&copy_btn);
        actions.append(&close_btn);
        card.append(&actions);

        self.present_card(card, ModalKind::Preview);
    }

    /// Show the 2-column Linux Keyboard Shortcuts cheatsheet (`?`).
    pub fn show_shortcuts(&self) {
        clear_box(&self.card_holder);

        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(14)
            .width_request(760)
            .css_classes(["hc-modal-card"])
            .build();

        let head = gtk4::Box::builder().spacing(8).build();
        let title_col = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        title_col.append(
            &gtk4::Label::builder()
                .label("Keyboard Shortcuts")
                .xalign(0.0)
                .css_classes(["hc-card-title"])
                .build(),
        );
        title_col.append(
            &gtk4::Label::builder()
                .label("Single-letter keys apply in Normal Mode · Esc peels back one layer at a time and never cancels running turns")
                .xalign(0.0)
                .wrap(true)
                .css_classes(["hc-card-subtitle"])
                .build(),
        );
        let close_btn = gtk4::Button::builder()
            .label("×")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .build();
        {
            let this = self.clone();
            close_btn.connect_clicked(move |_| this.close());
        }
        head.append(&title_col);
        head.append(&close_btn);
        card.append(&head);

        let grid = gtk4::Grid::builder()
            .column_spacing(28)
            .row_spacing(12)
            .column_homogeneous(true)
            .build();

        let left_col = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .build();
        left_col.append(&shortcut_section(
            "NAVIGATION & SCROLLING",
            &[
                ("j / k", "Scroll down / up smoothly"),
                ("Ctrl+d / Ctrl+u", "Scroll half-page down / up"),
                ("Ctrl+y", "Scroll one line up"),
                ("gg / G", "Jump to top / bottom"),
                ("Ctrl+o / Ctrl+i", "Jump back / forward in history"),
            ],
        ));
        left_col.append(&shortcut_section(
            "SEARCH & FIND",
            &[
                ("/  or  Ctrl+f", "Find in page (or focus drawer search)"),
                ("n / N", "Next / previous find match"),
                ("h  then  /", "Open drawer and search conversations"),
            ],
        ));
        left_col.append(&shortcut_section(
            "ESCAPE PRECEDENCE",
            &[
                ("1 · Esc", "Blur active input (or close Find if focused)"),
                ("2 · Esc", "Close modal overlay or export sheet"),
                ("3 · Esc", "Close slide-over drawer"),
                ("4 · Esc", "Close Find bar & clear highlights"),
                ("5 · Esc", "Reset selected card day, then close window"),
            ],
        ));

        let right_col = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .build();
        right_col.append(&shortcut_section(
            "COMPOSER & ACTIONS",
            &[
                ("i  or  c", "Focus the Ask Computer composer"),
                ("y / Y", "Copy selection or full thread / always full MD"),
                ("#", "Copy active thread / turn reference"),
                ("v", "Save conversation to Obsidian vault"),
                ("Ctrl+e", "Open Export sheet (.md, .html, .txt)"),
                ("s", "Read aloud, or stop reading"),
                ("I / D", "Toggle Turn Info strip / editorial drop caps"),
                ("?", "Toggle this shortcuts cheatsheet"),
                ("q / Ctrl+w / Ctrl+q", "Close window"),
            ],
        ));
        right_col.append(&shortcut_section(
            "DRAWER & INPUT MODE",
            &[
                ("h / M", "Toggle Conversations drawer / open Memory"),
                ("p / s / m", "Projects / Schedules / Memory (drawer open)"),
                ("j / k / ↑ / ↓ / ⏎", "Navigate & open drawer items"),
                ("Enter", "Send prompt (or queue follow-up)"),
                ("Shift+⏎ / Ctrl+⏎", "Insert newline in composer"),
                ("Ctrl+Shift+⏎", "Interrupt and steer active stream"),
                ("Ctrl+g / Ctrl+s", "External $EDITOR / Save durable memory"),
            ],
        ));

        grid.attach(&left_col, 0, 0, 1, 1);
        grid.attach(&right_col, 1, 0, 1, 1);

        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(560)
            .propagate_natural_height(true)
            .child(&grid)
            .build();
        card.append(&scroll);

        self.present_card(card, ModalKind::Shortcuts);
    }

    fn present_card(&self, card: gtk4::Box, modal_kind: ModalKind) {
        // Keep clicks inside the card from dismissing via the backdrop scrim.
        let swallow = gtk4::GestureClick::new();
        swallow.connect_pressed(|g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::None);
        });
        card.add_controller(swallow);

        self.card_holder.append(&card);
        self.scrim.set_visible(true);
        self.card_holder.set_visible(true);
        self.kind.set(modal_kind);
    }
}

fn shortcut_section(title: &str, rows: &[(&str, &str)]) -> gtk4::Box {
    let section = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(5)
        .build();
    section.append(
        &gtk4::Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["hc-card-section-title"])
            .build(),
    );
    for (keys, desc) in rows {
        let row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .build();
        row.append(
            &gtk4::Label::builder()
                .label(*keys)
                .xalign(0.0)
                .css_classes(["hc-keycap"])
                .build(),
        );
        row.append(
            &gtk4::Label::builder()
                .label(*desc)
                .xalign(0.0)
                .hexpand(true)
                .wrap(true)
                .css_classes(["hc-card-item-sub"])
                .build(),
        );
        section.append(&row);
    }
    section
}

/* --------------------------------------------------------------------------
Toast / Snackbar Stack
-------------------------------------------------------------------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Ok,
    Warn,
    Error,
}

#[derive(Clone)]
pub struct ExportToastCallbacks {
    pub on_copy_path: Rc<dyn Fn(PathBuf)>,
    pub on_open_file: Rc<dyn Fn(PathBuf)>,
    pub on_open_folder: Rc<dyn Fn(PathBuf)>,
    pub on_copy_content: Rc<dyn Fn(PathBuf)>,
}

#[derive(Clone)]
pub struct ToastStackWidgets {
    pub root: gtk4::Box,
    active_toasts: Rc<RefCell<Vec<gtk4::Box>>>,
}

impl ToastStackWidgets {
    pub fn build() -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::End)
            .margin_end(18)
            .margin_bottom(96)
            .can_target(true)
            .build();
        Self {
            root,
            active_toasts: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub fn show(&self, message: &str, kind: ToastKind) {
        let prefix = match kind {
            ToastKind::Ok => "✓ ",
            ToastKind::Warn => "⚠ ",
            ToastKind::Error => "✕ ",
            ToastKind::Info => "",
        };
        let toast = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk4::Align::End)
            .css_classes(["hc-toast"])
            .build();
        toast.append(
            &gtk4::Label::builder()
                .label(format!("{prefix}{message}"))
                .wrap(true)
                .max_width_chars(56)
                .xalign(0.0)
                .build(),
        );
        self.push_toast(toast, Duration::from_millis(3200));
    }

    pub fn show_export(
        &self,
        filename: &str,
        path: PathBuf,
        dir: PathBuf,
        callbacks: ExportToastCallbacks,
    ) {
        let toast = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .halign(gtk4::Align::End)
            .css_classes(["hc-toast"])
            .build();
        toast.append(
            &gtk4::Label::builder()
                .label(format!("✓ Exported {filename}"))
                .ellipsize(pango::EllipsizeMode::Middle)
                .max_width_chars(54)
                .xalign(0.0)
                .build(),
        );

        let btns = gtk4::Box::builder().spacing(6).build();

        let make_btn = |label: &str| {
            gtk4::Button::builder()
                .label(label)
                .css_classes(["hc-toast-btn"])
                .focusable(false)
                .build()
        };

        let copy_path_btn = make_btn("Copy Path");
        {
            let p = path.clone();
            let cb = Rc::clone(&callbacks.on_copy_path);
            copy_path_btn.connect_clicked(move |_| cb(p.clone()));
        }

        let open_file_btn = make_btn("Open File");
        {
            let p = path.clone();
            let cb = Rc::clone(&callbacks.on_open_file);
            open_file_btn.connect_clicked(move |_| cb(p.clone()));
        }

        let open_dir_btn = make_btn("Open Folder");
        {
            let d = dir;
            let cb = Rc::clone(&callbacks.on_open_folder);
            open_dir_btn.connect_clicked(move |_| cb(d.clone()));
        }

        let copy_content_btn = make_btn("Copy Content");
        {
            let p = path;
            let cb = Rc::clone(&callbacks.on_copy_content);
            copy_content_btn.connect_clicked(move |_| cb(p.clone()));
        }

        btns.append(&copy_path_btn);
        btns.append(&open_file_btn);
        btns.append(&open_dir_btn);
        btns.append(&copy_content_btn);
        toast.append(&btns);

        self.push_toast(toast, Duration::from_millis(8500));
    }

    fn push_toast(&self, toast: gtk4::Box, ttl: Duration) {
        {
            let mut list = self.active_toasts.borrow_mut();
            while list.len() >= 4 {
                let oldest = list.remove(0);
                if oldest.parent().is_some() {
                    self.root.remove(&oldest);
                }
            }
            list.push(toast.clone());
        }
        self.root.append(&toast);

        let root_weak = self.root.downgrade();
        let toast_weak = toast.downgrade();
        let list_ref = Rc::clone(&self.active_toasts);
        glib::timeout_add_local_once(ttl, move || {
            if let Some(t) = toast_weak.upgrade() {
                list_ref.borrow_mut().retain(|x| x != &t);
                if let Some(root) = root_weak.upgrade()
                    && t.parent().is_some()
                {
                    root.remove(&t);
                }
            }
        });
    }
}
