//! Material Design 3 Expressive window chrome for `hey-computer-viewer`:
//!
//! - Floating Topbar (`.hc-topbar`)
//! - Slide-Over 4-Tab Drawer (`.hc-drawer` + clickable `.hc-scrim`)
//! - Floating Composer Dock (`.hc-composer-dock`) with unsent card-changes chip,
//!   slash profile prefix parsing, profile selector, `Steer now`, `Edit`, and `Send`

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::{glib, pango, prelude::*};
use hey_computer::copy;
use hey_computer::memory::MemorySnapshot;
use hey_computer::projects::ProjectStatus;
use hey_computer::store;

use super::loader::{ViewerHistoryFeed, ViewerProjectSummary, ViewerScheduleSummary};
use super::markdown_view::clear_box;
use super::state::DrawerTab;

/* --------------------------------------------------------------------------
Floating Topbar
-------------------------------------------------------------------------- */

#[derive(Clone)]
pub struct TopbarCallbacks {
    pub on_toggle_drawer: Rc<dyn Fn()>,
    pub on_copy_id: Rc<dyn Fn()>,
    pub on_toggle_speak: Rc<dyn Fn()>,
    pub on_copy_markdown: Rc<dyn Fn()>,
    pub on_toggle_info: Rc<dyn Fn()>,
    pub on_toggle_help: Rc<dyn Fn()>,
}

#[derive(Clone)]
pub struct TopbarWidgets {
    pub root: gtk4::Box,
    pub drawer_btn: gtk4::Button,
    pub title_label: gtk4::Label,
    pub id_chip_btn: gtk4::Button,
    pub speak_btn: gtk4::Button,
    pub info_btn: gtk4::Button,
}

impl TopbarWidgets {
    pub fn build(callbacks: TopbarCallbacks) -> Self {
        let wrap = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .css_classes(["hc-topbar-wrap"])
            .build();

        let bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .hexpand(true)
            .css_classes(["hc-topbar"])
            .build();

        let drawer_box = gtk4::Box::builder().spacing(6).build();
        drawer_box.append(&gtk4::Label::new(Some("☰")));
        drawer_box.append(&gtk4::Label::new(Some(
            &copy::shared().sections.conversations,
        )));
        drawer_box.append(
            &gtk4::Label::builder()
                .label("h")
                .css_classes(["hc-keycap"])
                .build(),
        );
        let drawer_btn = gtk4::Button::builder()
            .child(&drawer_box)
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Toggle navigation drawer (h)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_toggle_drawer);
            drawer_btn.connect_clicked(move |_| cb());
        }

        let title_label = gtk4::Label::builder()
            .label(&copy::shared().brand.app)
            .css_classes(["hc-topbar-title"])
            .ellipsize(pango::EllipsizeMode::End)
            .xalign(0.0)
            .hexpand(true)
            .build();

        let id_chip_btn = gtk4::Button::builder()
            .label("")
            .css_classes(["hc-id-chip"])
            .focusable(false)
            .visible(false)
            .tooltip_text("Copy thread / turn reference (#)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_copy_id);
            id_chip_btn.connect_clicked(move |_| cb());
        }

        let speak_btn = gtk4::Button::builder()
            .label("Speak")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Read aloud or stop reading (s)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_toggle_speak);
            speak_btn.connect_clicked(move |_| cb());
        }

        let copy_btn = gtk4::Button::builder()
            .label("Copy")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Copy conversation Markdown (y)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_copy_markdown);
            copy_btn.connect_clicked(move |_| cb());
        }

        let info_btn = gtk4::Button::builder()
            .label("Info")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Toggle per-turn metadata info strip (I)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_toggle_info);
            info_btn.connect_clicked(move |_| cb());
        }

        let help_btn = gtk4::Button::builder()
            .label("?")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Keyboard shortcuts (?)")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_toggle_help);
            help_btn.connect_clicked(move |_| cb());
        }

        bar.append(&drawer_btn);
        bar.append(&title_label);
        bar.append(&id_chip_btn);
        bar.append(&speak_btn);
        bar.append(&copy_btn);
        bar.append(&info_btn);
        bar.append(&help_btn);

        wrap.append(&bar);

        Self {
            root: wrap,
            drawer_btn,
            title_label,
            id_chip_btn,
            speak_btn,
            info_btn,
        }
    }

    pub fn update(
        &self,
        title: &str,
        id_chip: Option<&str>,
        drawer_open: bool,
        tts_playing: bool,
        show_turn_info: bool,
    ) {
        self.title_label.set_label(title);
        if let Some(chip) = id_chip.filter(|s| !s.is_empty()) {
            self.id_chip_btn.set_label(chip);
            self.id_chip_btn.set_visible(true);
        } else {
            self.id_chip_btn.set_visible(false);
        }

        set_css_flag(&self.drawer_btn, "hc-accent", drawer_open);
        set_css_flag(&self.speak_btn, "hc-accent", tts_playing);
        self.speak_btn
            .set_label(if tts_playing { "Stop" } else { "Speak" });
        set_css_flag(&self.info_btn, "hc-accent", show_turn_info);
    }
}

/* --------------------------------------------------------------------------
Slide-Over 4-Tab Drawer
-------------------------------------------------------------------------- */

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrawerItemTarget {
    ActiveThread { turn_id: u64 },
    HistoryTurn { turn_id: u64 },
    Project { slug: String },
    Schedule { target: String },
}

#[derive(Clone)]
pub struct DrawerCallbacks {
    pub on_close: Rc<dyn Fn()>,
    pub on_select_tab: Rc<dyn Fn(DrawerTab)>,
    pub on_search_changed: Rc<dyn Fn(String)>,
    pub on_toggle_projects_scope: Rc<dyn Fn()>,
    pub on_open_projects_overview: Rc<dyn Fn()>,
    pub on_open_schedules_overview: Rc<dyn Fn()>,
    pub on_refresh_schedules: Rc<dyn Fn()>,
    pub on_new_conversation: Rc<dyn Fn()>,
    pub on_activate_item: Rc<dyn Fn(DrawerItemTarget)>,
    pub on_reload_memory: Rc<dyn Fn()>,
    pub on_save_memory: Rc<dyn Fn(String)>,
}

#[derive(Clone)]
pub struct DrawerWidgets {
    pub scrim: gtk4::Box,
    pub panel: gtk4::Box,
    pub tab_conversations: gtk4::Button,
    pub tab_projects: gtk4::Button,
    pub tab_schedules: gtk4::Button,
    pub tab_memory: gtk4::Button,
    pub search_row: gtk4::Box,
    pub search_entry: gtk4::Entry,
    pub search_clear_btn: gtk4::Button,
    pub conversations_bar: gtk4::Box,
    pub projects_bar: gtk4::Box,
    pub projects_scope_btn: gtk4::Button,
    pub schedules_bar: gtk4::Box,
    pub list_scroll: gtk4::ScrolledWindow,
    pub list_box: gtk4::Box,
    pub memory_pane: gtk4::Box,
    pub memory_path_label: gtk4::Label,
    pub memory_budget_bar: gtk4::ProgressBar,
    pub memory_budget_label: gtk4::Label,
    pub memory_error_banner: gtk4::Label,
    pub memory_readonly_expander: gtk4::Expander,
    pub memory_readonly_box: gtk4::Box,
    pub memory_text_view: gtk4::TextView,
    pub items: Rc<RefCell<Vec<DrawerItemTarget>>>,
    pub row_widgets: Rc<RefCell<Vec<gtk4::Box>>>,
    pub selected_index: Rc<Cell<usize>>,
    active_tab: Rc<Cell<DrawerTab>>,
    suppress_search_signal: Rc<Cell<bool>>,
    search_debounce: Rc<RefCell<Option<glib::SourceId>>>,
    memory_ro_overhead: Rc<Cell<usize>>,
    memory_max_chars: Rc<Cell<usize>>,
    on_activate_item: Rc<dyn Fn(DrawerItemTarget)>,
}

impl DrawerWidgets {
    pub fn build(callbacks: DrawerCallbacks) -> Self {
        let scrim = gtk4::Box::builder()
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .css_classes(["hc-scrim"])
            .build();
        {
            let click = gtk4::GestureClick::new();
            let on_close = Rc::clone(&callbacks.on_close);
            click.connect_released(move |_, _, _, _| on_close());
            scrim.add_controller(click);
        }

        let panel = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .width_request(390)
            .halign(gtk4::Align::Start)
            .vexpand(true)
            .visible(false)
            .css_classes(["hc-drawer"])
            .build();
        // Swallow clicks inside the drawer panel so they never hit the scrim.
        let panel_click = gtk4::GestureClick::new();
        panel_click.connect_pressed(|g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::None);
        });
        panel.add_controller(panel_click);

        let sec = &copy::shared().sections;
        let tabs_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .build();

        let make_tab = |label: &str, tab: DrawerTab| {
            let btn = gtk4::Button::builder()
                .label(label)
                .css_classes(["hc-drawer-tab"])
                .focusable(false)
                .build();
            let cb = Rc::clone(&callbacks.on_select_tab);
            btn.connect_clicked(move |_| cb(tab));
            btn
        };
        let tab_conversations = make_tab(&sec.conversations, DrawerTab::Conversations);
        let tab_projects = make_tab(&sec.projects, DrawerTab::Projects);
        let tab_schedules = make_tab(&sec.schedules, DrawerTab::Schedules);
        let tab_memory = make_tab(&sec.memory, DrawerTab::Memory);

        tabs_row.append(&tab_conversations);
        tabs_row.append(&tab_projects);
        tabs_row.append(&tab_schedules);
        tabs_row.append(&tab_memory);
        panel.append(&tabs_row);

        // Search row
        let search_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        let search_entry = gtk4::Entry::builder()
            .placeholder_text(&copy::shared().menus.history.placeholder)
            .hexpand(true)
            .css_classes(["hc-drawer-search"])
            .build();
        let search_clear_btn = gtk4::Button::builder()
            .label("×")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .visible(false)
            .tooltip_text("Clear search")
            .build();
        search_row.append(&search_entry);
        search_row.append(&search_clear_btn);
        panel.append(&search_row);

        let active_tab = Rc::new(Cell::new(DrawerTab::Conversations));
        let suppress_search_signal = Rc::new(Cell::new(false));
        let search_debounce: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

        {
            let entry_clone = search_entry.clone();
            search_clear_btn.connect_clicked(move |_| {
                entry_clone.set_text("");
                entry_clone.grab_focus();
            });
        }

        {
            let clear_btn = search_clear_btn.clone();
            let on_search = Rc::clone(&callbacks.on_search_changed);
            let tab_cell = Rc::clone(&active_tab);
            let suppress = Rc::clone(&suppress_search_signal);
            let debounce = Rc::clone(&search_debounce);
            search_entry.connect_changed(move |entry| {
                let text = entry.text().to_string();
                clear_btn.set_visible(!text.is_empty());
                if suppress.get() {
                    return;
                }
                if let Some(prev) = debounce.borrow_mut().take() {
                    prev.remove();
                }
                if tab_cell.get() == DrawerTab::Conversations {
                    let cb = Rc::clone(&on_search);
                    let deb_ref = Rc::clone(&debounce);
                    let sid = glib::timeout_add_local_once(Duration::from_millis(130), move || {
                        deb_ref.borrow_mut().take();
                        cb(text);
                    });
                    *debounce.borrow_mut() = Some(sid);
                } else {
                    on_search(text);
                }
            });
        }

        // Conversations quick-action bar
        let conversations_bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        let new_conv_btn = gtk4::Button::builder()
            .label("+ New Conversation")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .hexpand(true)
            .build();
        {
            let cb = Rc::clone(&callbacks.on_new_conversation);
            new_conv_btn.connect_clicked(move |_| cb());
        }
        conversations_bar.append(&new_conv_btn);
        panel.append(&conversations_bar);

        // Projects bar (scope toggle + overview button)
        let projects_bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .build();
        let projects_scope_btn = gtk4::Button::builder()
            .label("Active & planning")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .hexpand(true)
            .build();
        {
            let cb = Rc::clone(&callbacks.on_toggle_projects_scope);
            projects_scope_btn.connect_clicked(move |_| cb());
        }
        let projects_overview_btn = gtk4::Button::builder()
            .label("Overview →")
            .css_classes(["hc-pill-btn", "hc-accent"])
            .focusable(false)
            .build();
        {
            let cb = Rc::clone(&callbacks.on_open_projects_overview);
            projects_overview_btn.connect_clicked(move |_| cb());
        }
        projects_bar.append(&projects_scope_btn);
        projects_bar.append(&projects_overview_btn);
        panel.append(&projects_bar);

        // Schedules bar (overview + refresh)
        let schedules_bar = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .build();
        let schedules_overview_btn = gtk4::Button::builder()
            .label("All Schedules →")
            .css_classes(["hc-pill-btn", "hc-accent"])
            .focusable(false)
            .hexpand(true)
            .build();
        {
            let cb = Rc::clone(&callbacks.on_open_schedules_overview);
            schedules_overview_btn.connect_clicked(move |_| cb());
        }
        let schedules_refresh_btn = gtk4::Button::builder()
            .label("↻")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .tooltip_text("Refresh schedules")
            .build();
        {
            let cb = Rc::clone(&callbacks.on_refresh_schedules);
            schedules_refresh_btn.connect_clicked(move |_| cb());
        }
        schedules_bar.append(&schedules_overview_btn);
        schedules_bar.append(&schedules_refresh_btn);
        panel.append(&schedules_bar);

        // Scrollable list area
        let list_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(0)
            .build();
        let list_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .child(&list_box)
            .build();
        panel.append(&list_scroll);

        // Memory editor pane
        let memory_pane = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .vexpand(true)
            .visible(false)
            .build();

        let memory_path_label = gtk4::Label::builder()
            .label("Loading memory…")
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::Middle)
            .css_classes(["hc-meta-text"])
            .build();
        memory_pane.append(&memory_path_label);

        let budget_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .build();
        let memory_budget_bar = gtk4::ProgressBar::new();
        let memory_budget_label = gtk4::Label::builder()
            .label("")
            .xalign(0.0)
            .css_classes(["hc-meta-text"])
            .build();
        budget_row.append(&memory_budget_bar);
        budget_row.append(&memory_budget_label);
        memory_pane.append(&budget_row);

        let memory_error_banner = gtk4::Label::builder()
            .label("")
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["hc-status-banner", "hc-error"])
            .build();
        memory_pane.append(&memory_error_banner);

        let memory_readonly_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .build();
        let memory_readonly_expander = gtk4::Expander::builder()
            .label("Read-only sources (0)")
            .child(&memory_readonly_box)
            .visible(false)
            .build();
        memory_pane.append(&memory_readonly_expander);

        let memory_text_view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .monospace(true)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .css_classes(["hc-memory-editor"])
            .build();
        let mem_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .child(&memory_text_view)
            .build();
        memory_pane.append(&mem_scroll);

        let mem_actions = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk4::Align::End)
            .build();
        let reload_mem_btn = gtk4::Button::builder()
            .label("Reload")
            .css_classes(["hc-pill-btn"])
            .focusable(false)
            .build();
        {
            let cb = Rc::clone(&callbacks.on_reload_memory);
            reload_mem_btn.connect_clicked(move |_| cb());
        }
        let save_mem_btn = gtk4::Button::builder()
            .label("Save [^S]")
            .css_classes(["hc-pill-btn", "hc-primary-filled"])
            .focusable(false)
            .build();
        {
            let cb = Rc::clone(&callbacks.on_save_memory);
            let tv = memory_text_view.clone();
            save_mem_btn.connect_clicked(move |_| {
                let buf = tv.buffer();
                let content = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                cb(content);
            });
        }
        mem_actions.append(&reload_mem_btn);
        mem_actions.append(&save_mem_btn);
        memory_pane.append(&mem_actions);
        panel.append(&memory_pane);

        let memory_ro_overhead = Rc::new(Cell::new(0usize));
        let memory_max_chars = Rc::new(Cell::new(0usize));
        {
            let bar = memory_budget_bar.clone();
            let lbl = memory_budget_label.clone();
            let ro = Rc::clone(&memory_ro_overhead);
            let max_c = Rc::clone(&memory_max_chars);
            memory_text_view.buffer().connect_changed(move |buf| {
                let max_val = max_c.get();
                if max_val == 0 {
                    return;
                }
                let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
                let used = text.trim().chars().count();
                let combined = if used > 0 { used + ro.get() } else { ro.get() };
                update_budget_widgets(&bar, &lbl, combined, max_val);
            });
        }

        Self {
            scrim,
            panel,
            tab_conversations,
            tab_projects,
            tab_schedules,
            tab_memory,
            search_row,
            search_entry,
            search_clear_btn,
            conversations_bar,
            projects_bar,
            projects_scope_btn,
            schedules_bar,
            list_scroll,
            list_box,
            memory_pane,
            memory_path_label,
            memory_budget_bar,
            memory_budget_label,
            memory_error_banner,
            memory_readonly_expander,
            memory_readonly_box,
            memory_text_view,
            items: Rc::new(RefCell::new(Vec::new())),
            row_widgets: Rc::new(RefCell::new(Vec::new())),
            selected_index: Rc::new(Cell::new(0)),
            active_tab,
            suppress_search_signal,
            search_debounce,
            memory_ro_overhead,
            memory_max_chars,
            on_activate_item: callbacks.on_activate_item,
        }
    }

    pub fn set_open(&self, open: bool) {
        self.scrim.set_visible(open);
        self.panel.set_visible(open);
    }

    pub fn set_tab(&self, tab: DrawerTab, projects_show_all: bool, active_count: usize) {
        self.active_tab.set(tab);
        let conv_label = if active_count > 0 {
            format!("{} ({active_count})", copy::shared().sections.conversations)
        } else {
            copy::shared().sections.conversations.clone()
        };
        self.tab_conversations.set_label(&conv_label);

        set_css_flag(
            &self.tab_conversations,
            "hc-tab-active",
            tab == DrawerTab::Conversations,
        );
        set_css_flag(
            &self.tab_projects,
            "hc-tab-active",
            tab == DrawerTab::Projects,
        );
        set_css_flag(
            &self.tab_schedules,
            "hc-tab-active",
            tab == DrawerTab::Schedules,
        );
        set_css_flag(&self.tab_memory, "hc-tab-active", tab == DrawerTab::Memory);

        let is_memory = tab == DrawerTab::Memory;
        self.search_row.set_visible(!is_memory);
        self.list_scroll.set_visible(!is_memory);
        self.memory_pane.set_visible(is_memory);

        self.conversations_bar
            .set_visible(tab == DrawerTab::Conversations);
        self.projects_bar.set_visible(tab == DrawerTab::Projects);
        self.schedules_bar.set_visible(tab == DrawerTab::Schedules);

        self.projects_scope_btn.set_label(if projects_show_all {
            "Showing all"
        } else {
            "Active & planning"
        });

        let menus = &copy::shared().menus;
        let placeholder = match tab {
            DrawerTab::Conversations => menus.history.placeholder.as_str(),
            DrawerTab::Projects => menus.projects.placeholder.as_str(),
            DrawerTab::Schedules => menus.schedules.placeholder.as_str(),
            DrawerTab::Memory => "",
        };
        self.search_entry.set_placeholder_text(Some(placeholder));
    }

    pub fn set_search_text_silent(&self, query: &str) {
        if let Some(prev) = self.search_debounce.borrow_mut().take() {
            prev.remove();
        }
        self.suppress_search_signal.set(true);
        self.search_entry.set_text(query);
        self.search_clear_btn.set_visible(!query.is_empty());
        self.suppress_search_signal.set(false);
    }

    pub fn memory_text(&self) -> String {
        let buf = self.memory_text_view.buffer();
        buf.text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string()
    }

    pub fn set_memory_snapshot(&self, snap: &MemorySnapshot) {
        self.memory_error_banner.set_visible(false);
        self.memory_path_label
            .set_label(&snap.target_file.display().to_string());
        let overhead = snap
            .combined_used_chars
            .saturating_sub(snap.target_used_chars);
        self.memory_ro_overhead.set(overhead);
        self.memory_max_chars.set(snap.max_chars);
        update_budget_widgets(
            &self.memory_budget_bar,
            &self.memory_budget_label,
            snap.combined_used_chars,
            snap.max_chars,
        );

        clear_box(&self.memory_readonly_box);
        if snap.read_only.is_empty() {
            self.memory_readonly_expander.set_visible(false);
        } else {
            self.memory_readonly_expander.set_label(Some(&format!(
                "Read-only sources ({})",
                snap.read_only.len()
            )));
            for ro in &snap.read_only {
                let card = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Vertical)
                    .spacing(3)
                    .css_classes(["hc-meta-cell"])
                    .build();
                card.append(
                    &gtk4::Label::builder()
                        .label(format!("{} ({} chars)", ro.path.display(), ro.chars))
                        .xalign(0.0)
                        .ellipsize(pango::EllipsizeMode::Middle)
                        .css_classes(["hc-meta-cell-lbl"])
                        .build(),
                );
                card.append(
                    &gtk4::Label::builder()
                        .label(&ro.content)
                        .xalign(0.0)
                        .wrap(true)
                        .selectable(true)
                        .css_classes(["hc-card-text-note"])
                        .build(),
                );
                self.memory_readonly_box.append(&card);
            }
            self.memory_readonly_expander.set_visible(true);
        }

        self.memory_text_view
            .buffer()
            .set_text(&snap.target_content);
    }

    pub fn set_memory_error(&self, message: &str) {
        self.memory_error_banner.set_label(message);
        self.memory_error_banner.set_visible(true);
    }

    pub fn populate_conversations(&self, feed: &ViewerHistoryFeed, selected: usize) {
        let on_activate = &self.on_activate_item;
        clear_box(&self.list_box);
        let mut targets = Vec::new();
        let mut rows = Vec::new();

        if !feed.active_threads.is_empty() {
            self.list_box.append(&group_header_label("ACTIVE"));
            let active_len = feed.active_threads.len();
            for (idx, item) in feed.active_threads.iter().enumerate() {
                let target = DrawerItemTarget::ActiveThread {
                    turn_id: item.turn_id,
                };
                let row = build_drawer_row_box(idx == 0, idx + 1 == active_len);

                let top = gtk4::Box::builder().spacing(6).build();
                let dot_cls = match item.status.as_str() {
                    "needs_attention" => "hc-tone-warn-fg",
                    "queued" => "hc-meta-text",
                    _ => "hc-stream-dot",
                };
                top.append(
                    &gtk4::Label::builder()
                        .label("●")
                        .css_classes([dot_cls])
                        .build(),
                );
                top.append(
                    &gtk4::Label::builder()
                        .label(&item.title)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["hc-drawer-row-title"])
                        .build(),
                );
                if item.is_stt {
                    top.append(
                        &gtk4::Label::builder()
                            .label("STT")
                            .css_classes(["hc-card-badge"])
                            .build(),
                    );
                }
                top.append(
                    &gtk4::Label::builder()
                        .label(format_elapsed(item.elapsed_secs))
                        .css_classes(["hc-meta-text"])
                        .build(),
                );
                row.append(&top);

                let preview = item
                    .pending_question
                    .as_ref()
                    .map(|q| format!("? {}", q.question))
                    .or_else(|| item.latest_status.clone())
                    .unwrap_or_else(|| item.status.replace('_', " "));
                row.append(
                    &gtk4::Label::builder()
                        .label(&preview)
                        .xalign(0.0)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["hc-drawer-row-sub"])
                        .build(),
                );

                attach_row_click(&row, target.clone(), on_activate);
                self.list_box.append(&row);
                targets.push(target);
                rows.push(row);
            }
        }

        if feed.items.is_empty() && feed.active_threads.is_empty() {
            self.list_box.append(
                &gtk4::Label::builder()
                    .label(&copy::shared().empty.conversations)
                    .margin_top(28)
                    .css_classes(["hc-meta-text"])
                    .build(),
            );
        } else {
            let today = store::local_today_ymd();
            let yesterday = local_yesterday_ymd();
            let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
            for (idx, item) in feed.items.iter().enumerate() {
                let heading = date_group_heading(&item.created_date, &today, &yesterday);
                if let Some(last) = groups.last_mut()
                    && last.0 == heading
                {
                    last.1.push(idx);
                } else {
                    groups.push((heading, vec![idx]));
                }
            }

            for (group_title, indices) in groups {
                self.list_box.append(&group_header_label(&group_title));
                let len = indices.len();
                for (pos, item_idx) in indices.into_iter().enumerate() {
                    let entry = &feed.items[item_idx];
                    let target = DrawerItemTarget::HistoryTurn {
                        turn_id: entry.turn_id,
                    };
                    let row = build_drawer_row_box(pos == 0, pos + 1 == len);

                    let top = gtk4::Box::builder().spacing(6).build();
                    top.append(
                        &gtk4::Label::builder()
                            .label(&entry.title)
                            .xalign(0.0)
                            .hexpand(true)
                            .ellipsize(pango::EllipsizeMode::End)
                            .css_classes(["hc-drawer-row-title"])
                            .build(),
                    );
                    if entry.is_stt {
                        top.append(
                            &gtk4::Label::builder()
                                .label("STT")
                                .css_classes(["hc-card-badge"])
                                .build(),
                        );
                    }
                    if entry.turn_count > 1 {
                        top.append(
                            &gtk4::Label::builder()
                                .label(format!("{}t", entry.turn_count))
                                .css_classes(["hc-meta-text"])
                                .build(),
                        );
                    }
                    row.append(&top);

                    let mut sub_parts = Vec::new();
                    if let Some(ref slug) = entry.project_slug {
                        sub_parts.push(format!("[{slug}]"));
                    }
                    let preview = if !entry.snippet.trim().is_empty() {
                        entry.snippet.as_str()
                    } else if !entry.prompt.trim().is_empty() {
                        entry.prompt.as_str()
                    } else {
                        entry.created_at.as_str()
                    };
                    sub_parts.push(preview.to_string());
                    row.append(
                        &gtk4::Label::builder()
                            .label(sub_parts.join(" · "))
                            .xalign(0.0)
                            .ellipsize(pango::EllipsizeMode::End)
                            .css_classes(["hc-drawer-row-sub"])
                            .build(),
                    );

                    attach_row_click(&row, target.clone(), on_activate);
                    self.list_box.append(&row);
                    targets.push(target);
                    rows.push(row);
                }
            }
        }

        self.install_rows(targets, rows, selected);
    }

    pub fn populate_projects(
        &self,
        projects: &[ViewerProjectSummary],
        query: &str,
        show_all: bool,
        selected: usize,
    ) {
        let on_activate = &self.on_activate_item;
        clear_box(&self.list_box);
        let q = query.trim().to_lowercase();
        let filtered: Vec<&ViewerProjectSummary> = projects
            .iter()
            .filter(|p| {
                if !show_all
                    && !matches!(
                        p.summary.status,
                        ProjectStatus::Active | ProjectStatus::Planning
                    )
                {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                p.summary.title.to_lowercase().contains(&q)
                    || p.summary.slug.to_lowercase().contains(&q)
                    || p.summary.tags.iter().any(|t| t.to_lowercase().contains(&q))
                    || p.summary
                        .repos
                        .iter()
                        .any(|r| r.to_lowercase().contains(&q))
            })
            .collect();

        let mut targets = Vec::new();
        let mut rows = Vec::new();

        if filtered.is_empty() {
            self.list_box.append(
                &gtk4::Label::builder()
                    .label(&copy::shared().empty.projects)
                    .margin_top(28)
                    .css_classes(["hc-meta-text"])
                    .build(),
            );
        } else {
            self.list_box.append(&group_header_label(if show_all {
                "ALL PROJECTS"
            } else {
                "ACTIVE & PLANNING"
            }));
            let len = filtered.len();
            for (idx, proj) in filtered.into_iter().enumerate() {
                let target = DrawerItemTarget::Project {
                    slug: proj.summary.slug.clone(),
                };
                let row = build_drawer_row_box(idx == 0, idx + 1 == len);

                let top = gtk4::Box::builder().spacing(6).build();
                let title = if proj.summary.pinned {
                    format!("★ {}", proj.summary.title)
                } else {
                    proj.summary.title.clone()
                };
                top.append(
                    &gtk4::Label::builder()
                        .label(&title)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["hc-drawer-row-title"])
                        .build(),
                );
                let tone = project_status_tone(proj.summary.status);
                top.append(
                    &gtk4::Label::builder()
                        .label(proj.summary.status.as_str())
                        .css_classes(["hc-card-badge", tone])
                        .build(),
                );
                row.append(&top);

                let sub = format!(
                    "{} · {} threads{}",
                    proj.summary.slug,
                    proj.thread_count,
                    if proj.active_coding_count > 0 {
                        format!(" · {} coding", proj.active_coding_count)
                    } else {
                        String::new()
                    }
                );
                row.append(
                    &gtk4::Label::builder()
                        .label(&sub)
                        .xalign(0.0)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["hc-drawer-row-sub"])
                        .build(),
                );

                attach_row_click(&row, target.clone(), on_activate);
                self.list_box.append(&row);
                targets.push(target);
                rows.push(row);
            }
        }

        self.install_rows(targets, rows, selected);
    }

    pub fn populate_schedules(
        &self,
        schedules: &[ViewerScheduleSummary],
        query: &str,
        selected: usize,
    ) {
        let on_activate = &self.on_activate_item;
        clear_box(&self.list_box);
        let q = query.trim().to_lowercase();
        let filtered: Vec<&ViewerScheduleSummary> = schedules
            .iter()
            .filter(|s| {
                if q.is_empty() {
                    return true;
                }
                s.title.to_lowercase().contains(&q)
                    || s.name.to_lowercase().contains(&q)
                    || s.human_schedule.to_lowercase().contains(&q)
            })
            .collect();

        let mut targets = Vec::new();
        let mut rows = Vec::new();

        if filtered.is_empty() {
            self.list_box.append(
                &gtk4::Label::builder()
                    .label(&copy::shared().empty.schedules)
                    .margin_top(28)
                    .css_classes(["hc-meta-text"])
                    .build(),
            );
        } else {
            self.list_box.append(&group_header_label("SCHEDULES"));
            let len = filtered.len();
            for (idx, sched) in filtered.into_iter().enumerate() {
                let target = DrawerItemTarget::Schedule {
                    target: sched.name.clone(),
                };
                let row = build_drawer_row_box(idx == 0, idx + 1 == len);

                let top = gtk4::Box::builder().spacing(6).build();
                top.append(
                    &gtk4::Label::builder()
                        .label(&sched.title)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["hc-drawer-row-title"])
                        .build(),
                );
                let tone = schedule_status_tone(&sched.status);
                top.append(
                    &gtk4::Label::builder()
                        .label(&sched.status)
                        .css_classes(["hc-card-badge", tone])
                        .build(),
                );
                row.append(&top);

                let sub = match sched.next_run_local.as_deref() {
                    Some(next) => format!("{} · next {next}", sched.human_schedule),
                    None => sched.human_schedule.clone(),
                };
                row.append(
                    &gtk4::Label::builder()
                        .label(&sub)
                        .xalign(0.0)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["hc-drawer-row-sub"])
                        .build(),
                );

                attach_row_click(&row, target.clone(), on_activate);
                self.list_box.append(&row);
                targets.push(target);
                rows.push(row);
            }
        }

        self.install_rows(targets, rows, selected);
    }

    fn install_rows(&self, targets: Vec<DrawerItemTarget>, rows: Vec<gtk4::Box>, selected: usize) {
        let clamped = if targets.is_empty() {
            0
        } else {
            selected.min(targets.len() - 1)
        };
        if let Some(row) = rows.get(clamped) {
            row.add_css_class("hc-row-selected");
        }
        *self.items.borrow_mut() = targets;
        *self.row_widgets.borrow_mut() = rows;
        self.selected_index.set(clamped);
    }

    pub fn move_selection(&self, delta: isize) -> usize {
        let rows = self.row_widgets.borrow();
        let len = rows.len();
        if len == 0 {
            return 0;
        }
        let prev = self.selected_index.get().min(len - 1);
        let next = if delta < 0 {
            prev.saturating_sub((-delta) as usize)
        } else {
            (prev + delta as usize).min(len - 1)
        };
        if prev != next {
            rows[prev].remove_css_class("hc-row-selected");
            rows[next].add_css_class("hc-row-selected");
            self.selected_index.set(next);
            scroll_row_into_view(&self.list_scroll, &self.list_box, &rows[next]);
        }
        next
    }

    pub fn selected_target(&self) -> Option<DrawerItemTarget> {
        let items = self.items.borrow();
        items.get(self.selected_index.get()).cloned()
    }
}

fn scroll_row_into_view(scroll: &gtk4::ScrolledWindow, list_box: &gtk4::Box, row: &gtk4::Box) {
    if let Some(pt) = row.compute_point(list_box, &gtk4::graphene::Point::zero()) {
        let vadj = scroll.vadjustment();
        let top = f64::from(pt.y());
        let h = f64::from(row.height().max(48));
        let cur = vadj.value();
        let page = vadj.page_size();
        if top < cur {
            vadj.set_value(top.max(0.0));
        } else if top + h > cur + page {
            let max_v = (vadj.upper() - page).max(0.0);
            vadj.set_value((top + h - page + 8.0).clamp(0.0, max_v));
        }
    }
}

fn group_header_label(title: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(title)
        .xalign(0.0)
        .css_classes(["hc-drawer-group-lbl"])
        .build()
}

fn build_drawer_row_box(first: bool, last: bool) -> gtk4::Box {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .css_classes(["hc-drawer-row"])
        .build();
    if first {
        row.add_css_class("hc-row-first");
    }
    if last {
        row.add_css_class("hc-row-last");
    }
    row.set_cursor_from_name(Some("pointer"));
    row
}

fn attach_row_click(
    row: &gtk4::Box,
    target: DrawerItemTarget,
    on_activate: &Rc<dyn Fn(DrawerItemTarget)>,
) {
    let click = gtk4::GestureClick::new();
    let cb = Rc::clone(on_activate);
    click.connect_released(move |_, _, _, _| cb(target.clone()));
    row.add_controller(click);
}

fn local_yesterday_ymd() -> String {
    let y_ms = store::unix_timestamp_ms().saturating_sub(86_400_000);
    let formatted = store::format_local_timestamp(y_ms);
    formatted.get(..10).unwrap_or(&formatted).to_string()
}

fn date_group_heading(created_date: &str, today: &str, yesterday: &str) -> String {
    let d = created_date.trim();
    if d.is_empty() {
        "EARLIER".to_string()
    } else if d == today {
        "TODAY".to_string()
    } else if d == yesterday {
        "YESTERDAY".to_string()
    } else {
        d.to_string()
    }
}

fn format_elapsed(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    }
}

fn project_status_tone(status: ProjectStatus) -> &'static str {
    match status {
        ProjectStatus::Active => "hc-tone-good",
        ProjectStatus::Planning => "hc-tone-accent",
        ProjectStatus::Done => "hc-tone-warn",
        ProjectStatus::Archived => "hc-tone-neutral",
    }
}

fn schedule_status_tone(status: &str) -> &'static str {
    match status {
        "running" => "hc-tone-accent",
        "active" => "hc-tone-good",
        "failing" => "hc-tone-bad",
        _ => "hc-tone-neutral",
    }
}

fn update_budget_widgets(
    bar: &gtk4::ProgressBar,
    lbl: &gtk4::Label,
    used: usize,
    max_chars: usize,
) {
    let frac = if max_chars == 0 {
        0.0
    } else {
        (used as f64 / max_chars as f64).clamp(0.0, 1.0)
    };
    bar.set_fraction(frac);
    lbl.set_label(&format!("{used} / {max_chars} chars"));
    set_css_flag(lbl, "hc-tone-bad-fg", max_chars > 0 && used > max_chars);
}

/* --------------------------------------------------------------------------
Floating Composer Dock
-------------------------------------------------------------------------- */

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
            .css_classes(["hc-drawer-tab"])
            .focusable(false)
            .hexpand(true)
            .halign(gtk4::Align::Start)
            .build();
        let changes_clear_btn = gtk4::Button::builder()
            .label("×")
            .css_classes(["hc-drawer-tab"])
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
