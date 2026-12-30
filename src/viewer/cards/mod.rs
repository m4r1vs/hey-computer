//! Native GTK4 Material Design 3 Expressive widget card renderer.
//!
//! Renders declarative [`Card`] trees from [`WidgetSpec::view`] into native
//! GTK4 widgets styled by `super::theme` CSS classes and dynamic Material 3
//! wallpaper palette roles, with zero WebKitGTK / JavaScript runtime.

pub mod charts;
pub mod cover;
pub mod nodes;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::pango;
use gtk4::prelude::*;
use hey_computer::protocol::WidgetSpec;
use hey_computer::viewer_core::palette::{load_wallpaper_palette, resolved_material_roles};
use hey_computer::widget::tree::{
    Action, Card, CardState, Cover, Icon, Node, Scene, Token, Tone, Values,
};

use super::state::CardRuntimeState;

pub type HostActionCallback = Rc<dyn Fn(u64, String, String, String, bool, Values)>;
pub type DaySelectedCallback = Rc<dyn Fn(Option<(String, String)>)>;
pub type TextureCallback = Box<dyn FnOnce(Option<gdk::Texture>)>;
pub type StoredPictureLoader = Rc<dyn Fn(u64, String, String, TextureCallback)>;
pub type RemotePictureLoader = Rc<dyn Fn(String, TextureCallback)>;

/// Callbacks from interactive GTK4 widget cards back to the viewer host.
#[derive(Clone)]
pub struct CardCallbacks {
    pub on_prompt: Rc<dyn Fn(String)>,
    pub on_compose: Rc<dyn Fn(String, Option<String>)>,
    pub on_open_url: Rc<dyn Fn(String)>,
    /// `(turn_id, widget_id, control_name, action_id, sends, values)`
    pub on_host_action: HostActionCallback,
    /// Called whenever local unsent card input values change (to refresh composer `changesChip`).
    pub on_local_change: Rc<dyn Fn()>,
    /// Called when an `Hours` day row is selected (`Some((turn_key, widget_id))`) or reset (`None`).
    pub on_day_selected: DaySelectedCallback,
    /// Load a daemon-stored vault picture `(turn_id, widget_id, rev, on_loaded)`.
    pub load_stored_picture: StoredPictureLoader,
    /// Load a remote HTTPS picture `(url, on_loaded)`.
    pub load_remote_picture: RemotePictureLoader,
}

/// Context passed when building a native GTK4 card widget.
pub struct CardRenderCtx<'a> {
    pub turn_key: &'a str,
    pub turn_id: Option<u64>,
    pub widget: &'a WidgetSpec,
    pub superseded: bool,
    pub answering: bool,
    pub dark: bool,
    pub assets_dir: &'a Path,
    pub state: Rc<RefCell<CardRuntimeState>>,
    pub callbacks: CardCallbacks,
}

/// Normalized sRGB triplet (`0.0..=1.0`) for Cairo drawing.
pub(crate) type Rgb = (f64, f64, f64);

/// Resolved Material 3 Expressive colors used by Cairo chart renderers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChartPalette {
    pub primary: Rgb,
    pub on_primary: Rgb,
    pub primary_container: Rgb,
    pub on_primary_container: Rgb,
    pub secondary: Rgb,
    pub secondary_container: Rgb,
    pub surface: Rgb,
    pub on_surface: Rgb,
    pub on_surface_variant: Rgb,
    pub outline: Rgb,
    pub error: Rgb,
    pub on_error: Rgb,
    pub success: Rgb,
    pub on_success: Rgb,
    pub dark: bool,
}

impl ChartPalette {
    pub fn resolve(dark: bool) -> Self {
        let wp = load_wallpaper_palette();
        let roles: HashMap<&'static str, String> = resolved_material_roles(wp.as_ref(), dark)
            .into_iter()
            .collect();
        let get = |key: &str, fallback: &str| {
            roles
                .get(key)
                .map(String::as_str)
                .and_then(parse_hex_rgb_f64)
                .unwrap_or_else(|| parse_hex_rgb_f64(fallback).unwrap_or((0.5, 0.5, 0.5)))
        };
        Self {
            primary: get(
                "--md-sys-color-primary",
                if dark { "#9CCE99" } else { "#66800B" },
            ),
            on_primary: get(
                "--md-sys-color-on-primary",
                if dark { "#100F0F" } else { "#FFFCF0" },
            ),
            primary_container: get(
                "--md-sys-color-primary-container",
                if dark { "#2B3A26" } else { "#E4EBD0" },
            ),
            on_primary_container: get(
                "--md-sys-color-on-primary-container",
                if dark { "#E6F4E2" } else { "#1F2B04" },
            ),
            secondary: get(
                "--md-sys-color-secondary",
                if dark { "#D0A215" } else { "#AD8301" },
            ),
            secondary_container: get(
                "--md-sys-color-secondary-container",
                if dark { "#3F3D36" } else { "#E6DFC5" },
            ),
            surface: get(
                "--md-sys-color-surface",
                if dark { "#100F0F" } else { "#F2F0E5" },
            ),
            on_surface: get(
                "--md-sys-color-on-surface",
                if dark { "#CECDC3" } else { "#100F0F" },
            ),
            on_surface_variant: get(
                "--md-sys-color-on-surface-variant",
                if dark { "#878580" } else { "#575653" },
            ),
            outline: get(
                "--md-sys-color-outline",
                if dark { "#6F6E69" } else { "#878580" },
            ),
            error: get(
                "--md-sys-color-error",
                if dark { "#D14D41" } else { "#AF3029" },
            ),
            on_error: get(
                "--md-sys-color-on-error",
                if dark { "#100F0F" } else { "#FFFCF0" },
            ),
            success: get(
                "--md-sys-color-success",
                if dark { "#879A39" } else { "#66800B" },
            ),
            on_success: get(
                "--md-sys-color-on-success",
                if dark { "#100F0F" } else { "#FFFCF0" },
            ),
            dark,
        }
    }
}

type Updater = Box<dyn Fn()>;
type PagesSlot = (u32, usize, gtk4::Stack);

struct CoverSlot {
    container: gtk4::Box,
    default_cover: Cover,
}

/// Shared card-level context retained by signal handlers inside one rendered card.
pub(crate) struct CardEnv {
    pub turn_key: String,
    pub turn_id: Option<u64>,
    pub widget_id: String,
    pub widget_rev: String,
    pub card: Card,
    pub superseded: bool,
    pub answering: bool,
    pub dark: bool,
    pub assets_dir: PathBuf,
    pub state: Rc<RefCell<CardRuntimeState>>,
    pub callbacks: CardCallbacks,
    pub palette: ChartPalette,
    pub pages_count: Option<usize>,
    count_updaters: RefCell<Vec<Updater>>,
    portion_updaters: RefCell<Vec<Updater>>,
    cover_slot: RefCell<Option<CoverSlot>>,
    course_updaters: RefCell<Vec<Updater>>,
    pages_stacks: RefCell<Vec<PagesSlot>>,
    hours_updaters: RefCell<Vec<Updater>>,
}

impl CardEnv {
    /// Whether stateful inputs (`Item` checkbox, `Toggle`, `Slider`, `Choice`,
    /// `Field`, `Stepper`) are read-only.
    pub fn inputs_locked(&self) -> bool {
        self.card.state != CardState::Active || self.superseded || self.state.borrow().pending
    }

    /// Whether a control with `action` may be triggered right now.
    ///
    /// Even when `card.state == Done`, a `Button` remains enabled if and only if
    /// it carries a known non-`Unknown` action (and the card is neither superseded
    /// nor awaiting an RPC reply, nor blocked by an active turn when `action` sends).
    pub fn can_fire_action(&self, action: &Action, is_button: bool) -> bool {
        if self.superseded || self.state.borrow().pending {
            return false;
        }
        if !is_button && self.card.state != CardState::Active {
            return false;
        }
        match action {
            Action::Unknown => false,
            Action::Url { url } => is_safe_url(url),
            Action::Prompt { .. } | Action::Submit { .. } => !self.answering,
            Action::Compose { .. } => true,
            Action::Host { sends, .. } => !(*sends && self.answering),
        }
    }

    /// Execute `action` for `control_name` using the card's current input values.
    pub fn fire_action(&self, control_name: &str, action: &Action, is_button: bool) {
        if !self.can_fire_action(action, is_button) {
            return;
        }
        match action {
            Action::Prompt { text } => (self.callbacks.on_prompt)(text.clone()),
            Action::Compose { text, hint } => {
                (self.callbacks.on_compose)(text.clone(), hint.clone());
            }
            Action::Submit { text } => (self.callbacks.on_compose)(text.clone(), None),
            Action::Url { url } => {
                if is_safe_url(url) {
                    (self.callbacks.on_open_url)(url.clone());
                }
            }
            Action::Host { id, sends } => {
                if let Some(turn_id) = self.turn_id {
                    let values = self.state.borrow().values.clone();
                    (self.callbacks.on_host_action)(
                        turn_id,
                        self.widget_id.clone(),
                        control_name.to_string(),
                        id.clone(),
                        *sends,
                        values,
                    );
                }
            }
            Action::Unknown => {}
        }
    }

    pub fn register_count_updater(&self, updater: Updater) {
        self.count_updaters.borrow_mut().push(updater);
    }

    pub fn refresh_counts(&self) {
        for updater in self.count_updaters.borrow().iter() {
            updater();
        }
    }

    pub fn register_portion_updater(&self, updater: Updater) {
        self.portion_updaters.borrow_mut().push(updater);
    }

    pub fn refresh_portions(&self) {
        for updater in self.portion_updaters.borrow().iter() {
            updater();
        }
    }

    pub fn register_cover_slot(&self, container: gtk4::Box, default_cover: Cover) {
        *self.cover_slot.borrow_mut() = Some(CoverSlot {
            container,
            default_cover,
        });
    }

    pub fn register_course_updater(&self, updater: Updater) {
        self.course_updaters.borrow_mut().push(updater);
    }

    /// Select a `Course` point locally and swap the card's hero [`Cover`] in place.
    pub fn select_course_point(
        self: &Rc<Self>,
        point_idx: Option<usize>,
        cover_override: Option<Cover>,
    ) {
        self.state.borrow_mut().selected_course_point = point_idx;
        let slot_rebuild = {
            let slot_ref = self.cover_slot.borrow();
            slot_ref.as_ref().map(|slot| {
                let chosen = cover_override.unwrap_or_else(|| slot.default_cover.clone());
                (slot.container.clone(), chosen)
            })
        };
        if let Some((container, chosen_cover)) = slot_rebuild {
            while let Some(child) = container.first_child() {
                container.remove(&child);
            }
            container.append(&cover::build_cover(self, &chosen_cover, true));
        }
        for updater in self.course_updaters.borrow().iter() {
            updater();
        }
    }

    pub fn register_pages_stack(&self, default_current: u32, count: usize, stack: gtk4::Stack) {
        self.pages_stacks
            .borrow_mut()
            .push((default_current, count, stack));
    }

    pub fn register_hours_updater(&self, updater: Updater) {
        self.hours_updaters.borrow_mut().push(updater);
    }

    /// Select (or reset with `None`) a day row in `Cover.hours`, switching all
    /// `Node::Pages` stacks and notifying the host (`on_day_selected`).
    pub fn select_hours_row(&self, row_idx: Option<usize>) {
        self.state.borrow_mut().selected_hours_row = row_idx;
        for (default_current, count, stack) in self.pages_stacks.borrow().iter() {
            if *count == 0 {
                continue;
            }
            let target = row_idx
                .filter(|&r| r < *count)
                .unwrap_or((*default_current as usize).min(count.saturating_sub(1)));
            stack.set_visible_child_name(&format!("page-{target}"));
        }
        for updater in self.hours_updaters.borrow().iter() {
            updater();
        }
        let payload = row_idx.map(|_| (self.turn_key.clone(), self.widget_id.clone()));
        (self.callbacks.on_day_selected)(payload);
    }
}

/// Build a native Material Design 3 Expressive GTK4 widget for a [`WidgetSpec`].
/// Falls back cleanly to a compact summary card if `widget.view` is `None`.
pub fn build_card(ctx: CardRenderCtx<'_>) -> gtk4::Widget {
    let Some(card) = ctx
        .widget
        .view
        .as_ref()
        .and_then(|v| serde_json::from_value::<Card>(v.clone()).ok())
    else {
        return build_fallback_card(ctx.widget, ctx.superseded);
    };

    ctx.state.borrow_mut().seed_from_card(&card);

    let mut pages_count = None;
    card.walk(&mut |node| {
        if pages_count.is_none()
            && let Node::Pages { pages, .. } = node
        {
            pages_count = Some(pages.len());
        }
    });

    let selected_course = ctx.state.borrow().selected_course_point;
    let initial_override = find_course_cover(&card, selected_course);

    let is_done = card.state == CardState::Done || ctx.superseded;
    let has_cover_first = matches!(card.children.first(), Some(Node::Cover { .. }));
    let card_note = ctx.state.borrow().note.clone();

    let env = Rc::new(CardEnv {
        turn_key: ctx.turn_key.to_string(),
        turn_id: ctx.turn_id,
        widget_id: ctx.widget.id.clone(),
        widget_rev: ctx.widget.rev.clone().unwrap_or_default(),
        card,
        superseded: ctx.superseded,
        answering: ctx.answering,
        dark: ctx.dark,
        assets_dir: ctx.assets_dir.to_path_buf(),
        state: ctx.state,
        callbacks: ctx.callbacks,
        palette: ChartPalette::resolve(ctx.dark),
        pages_count,
        count_updaters: RefCell::new(Vec::new()),
        portion_updaters: RefCell::new(Vec::new()),
        cover_slot: RefCell::new(None),
        course_updaters: RefCell::new(Vec::new()),
        pages_stacks: RefCell::new(Vec::new()),
        hours_updaters: RefCell::new(Vec::new()),
    });

    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(if is_done {
            vec!["hc-card", "hc-card-done"]
        } else {
            vec!["hc-card"]
        })
        .hexpand(true)
        .build();
    root.set_overflow(gtk4::Overflow::Hidden);

    let body_start = if has_cover_first {
        if let Some(Node::Cover { cover, .. }) = env.card.children.first() {
            let slot_box = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .hexpand(true)
                .build();
            let active_cover = initial_override.as_ref().unwrap_or(cover);
            slot_box.append(&cover::build_cover(&env, active_cover, true));
            env.register_cover_slot(slot_box.clone(), cover.clone());
            root.append(&slot_box);
        }
        1
    } else {
        let head = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .css_classes(["hc-card-head"])
            .build();
        let title_lbl = gtk4::Label::builder()
            .label(&env.card.title)
            .css_classes(["hc-card-title"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .selectable(true)
            .build();
        head.append(&title_lbl);
        if let Some(sub) = env.card.subtitle.as_deref().filter(|s| !s.is_empty()) {
            let sub_lbl = gtk4::Label::builder()
                .label(sub)
                .css_classes(["hc-card-subtitle"])
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .selectable(true)
                .build();
            head.append(&sub_lbl);
        }
        root.append(&head);
        0
    };

    let body_children = &env.card.children[body_start..];
    if !body_children.is_empty() || card_note.is_some() {
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .css_classes(["hc-card-body"])
            .build();
        for child in body_children {
            body.append(&nodes::build_node(&env, child));
        }
        if let Some((msg, is_error)) = card_note {
            let banner = gtk4::Label::builder()
                .label(&msg)
                .css_classes(if is_error {
                    vec!["hc-status-banner", "hc-error"]
                } else {
                    vec!["hc-status-banner"]
                })
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .selectable(true)
                .build();
            body.append(&banner);
        }
        root.append(&body);
    }

    root.upcast()
}

fn find_course_cover(card: &Card, selected: Option<usize>) -> Option<Cover> {
    let idx = selected?;
    let mut found = None;
    card.walk(&mut |node| {
        if found.is_none()
            && let Node::Course { points, .. } = node
            && let Some(pt) = points.get(idx)
            && let Some(cov) = pt.cover.as_ref()
        {
            found = Some(cov.clone());
        }
    });
    found
}

fn build_fallback_card(widget: &WidgetSpec, superseded: bool) -> gtk4::Widget {
    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(if superseded {
            vec!["hc-card", "hc-card-done"]
        } else {
            vec!["hc-card"]
        })
        .hexpand(true)
        .build();
    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .css_classes(["hc-card-head"])
        .build();
    let title = if widget.title.trim().is_empty() {
        widget.kind.as_str()
    } else {
        widget.title.as_str()
    };
    head.append(
        &gtk4::Label::builder()
            .label(title)
            .css_classes(["hc-card-title"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .selectable(true)
            .build(),
    );
    if !widget.kind.is_empty() && widget.kind != title {
        head.append(
            &gtk4::Label::builder()
                .label(&widget.kind)
                .css_classes(["hc-card-subtitle"])
                .xalign(0.0)
                .build(),
        );
    }
    root.append(&head);
    root.upcast()
}

/// Map every [`Icon`] variant to a crisp Nerd Font / Unicode glyph (never raw enum names).
pub fn icon_glyph(icon: Icon) -> &'static str {
    match icon {
        Icon::Calendar => "\u{f00ed}", // nf-md-calendar
        Icon::Clock => "\u{f0150}",    // nf-md-clock_outline
        Icon::Place => "\u{f034e}",    // nf-md-map_marker
        Icon::Person => "\u{f0004}",   // nf-md-account
        Icon::Chat => "\u{f0b79}",     // nf-md-chat
        Icon::Mail => "\u{f01ee}",     // nf-md-email
        Icon::Video => "\u{f0567}",    // nf-md-video
        Icon::Train => "\u{f0518}",    // nf-md-train
        Icon::Bus => "\u{f00e7}",      // nf-md-bus
        Icon::Task => "\u{f0134}",     // nf-md-checkbox_marked_circle_outline
        Icon::Check => "\u{2713}",     // ✓
        Icon::Warning => "\u{26a0}",   // ⚠
        Icon::Error => "\u{2715}",     // ✕
        Icon::Info => "\u{2139}",      // ℹ
        Icon::Light => "\u{f0335}",    // nf-md-lightbulb
        Icon::Music => "\u{266a}",     // ♪
        Icon::Play => "\u{25b6}",      // ▶
        Icon::Link => "\u{f0339}",     // nf-md-link
        Icon::Code => "\u{f0174}",     // nf-md-code_tags
        Icon::Branch => "\u{e725}",    // nf-dev-git_branch
        Icon::Memory => "\u{f09d1}",   // nf-md-brain
        Icon::Note => "\u{f039a}",     // nf-md-note_text
        Icon::Way => "\u{f0583}",      // nf-md-walk
        Icon::Bike => "\u{f00a3}",     // nf-md-bike
        Icon::Car => "\u{f010b}",      // nf-md-car
        Icon::Plane => "\u{f001d}",    // nf-md-airplane
        Icon::Again => "\u{21bb}",     // ↻
        Icon::Globe => "\u{f059f}",    // nf-md-web
        Icon::None => "",
    }
}

/// Map every [`Scene`] variant to its WebP filename under `assets/scenes/`.
pub fn scene_filename(scene: Scene) -> Option<&'static str> {
    match scene {
        Scene::Sun => Some("sun.webp"),
        Scene::Partly => Some("partly.webp"),
        Scene::Fog => Some("fog.webp"),
        Scene::Rain => Some("rain.webp"),
        Scene::Storm => Some("storm.webp"),
        Scene::Snow => Some("snow.webp"),
        Scene::Dusk => Some("dusk.webp"),
        Scene::Night => Some("night.webp"),
        Scene::Drizzle => Some("drizzle.webp"),
        Scene::Gale => Some("gale.webp"),
        Scene::FogNight => Some("fog_night.webp"),
        Scene::SnowSun => Some("snow_sun.webp"),
        Scene::SnowNight => Some("snow_night.webp"),
        Scene::Cloud => Some("cloud.webp"),
        Scene::CloudNight => Some("cloud_night.webp"),
        Scene::RainNight => Some("rain_night.webp"),
        Scene::None => None,
    }
}

/// Validate that a clickable link URL uses a safe external scheme.
pub fn is_safe_url(url: &str) -> bool {
    let trimmed = url.trim();
    !trimmed.chars().any(char::is_control)
        && (trimmed.starts_with("https://")
            || trimmed.starts_with("http://")
            || trimmed.starts_with("mailto:"))
}

/// Validate that a remote image URL uses HTTP(S) without control characters.
pub fn is_safe_image_url(url: &str) -> bool {
    let trimmed = url.trim();
    !trimmed.chars().any(char::is_control)
        && (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
}

/// Foreground CSS class for a semantic [`Tone`].
pub fn tone_fg_class(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Accent => Some("hc-tone-accent-fg"),
        Tone::Good => Some("hc-tone-good-fg"),
        Tone::Warn => Some("hc-tone-warn-fg"),
        Tone::Bad => Some("hc-tone-bad-fg"),
        Tone::Neutral => None,
    }
}

/// Badge container CSS class for a semantic [`Tone`].
pub fn tone_badge_class(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Accent => Some("hc-tone-accent"),
        Tone::Good => Some("hc-tone-good"),
        Tone::Warn => Some("hc-tone-warn"),
        Tone::Bad => Some("hc-tone-bad"),
        Tone::Neutral => None,
    }
}

/// Format an integer temperature with a typographic minus sign (`−`).
pub fn format_degrees(value: i32) -> String {
    format!("{value}°").replace('-', "−")
}

/// Map a wire [`Token`] to [`markdown_reformed::highlight::Token`] for Flexoki colors.
pub fn widget_token_to_reformed(token: Token) -> markdown_reformed::highlight::Token {
    use markdown_reformed::highlight::Token as T;
    match token {
        Token::Fg => T::Fg,
        Token::Comment => T::Comment,
        Token::Kw => T::Kw,
        Token::Decl => T::Decl,
        Token::Num => T::Num,
        Token::Op => T::Op,
        Token::Type => T::Type,
        Token::Prim => T::Prim,
        Token::Str => T::Str,
        Token::Fn => T::Fn,
        Token::Const => T::Const,
        Token::Meta => T::Meta,
        Token::Module => T::Module,
        Token::Del => T::Del,
        Token::Title => T::Title,
        Token::Strong => T::Strong,
        Token::Em => T::Em,
    }
}

/// Snap a slider float reading to a valid integer step within `min..=max`.
pub fn snap_slider_value(min: i32, max: i32, step: u32, raw: f64) -> i32 {
    if max <= min {
        return min;
    }
    let step_i = i64::from(step.max(1));
    let min_i = i64::from(min);
    let max_i = i64::from(max);
    let max_steps = (max_i - min_i) / step_i;
    let clamped = raw.clamp(min_i as f64, max_i as f64);
    let steps = ((clamped - min_i as f64) / step_i as f64).round() as i64;
    let snapped = min_i + steps.clamp(0, max_steps) * step_i;
    snapped as i32
}

pub(crate) fn make_icon_label(icon: Icon, tone: Tone, size_px: f32) -> gtk4::Label {
    let glyph = icon_glyph(icon);
    let lbl = gtk4::Label::builder()
        .label(glyph)
        .valign(gtk4::Align::Center)
        .halign(gtk4::Align::Center)
        .build();
    let attrs = pango::AttrList::new();
    insert_pango_attr(
        &attrs,
        pango::AttrString::new_family(
            "Symbols Nerd Font, JetBrainsMono Nerd Font, Inter Nerd Font, sans-serif",
        )
        .into(),
        0,
        glyph.len(),
    );
    insert_pango_attr(
        &attrs,
        pango::AttrSize::new_size_absolute((size_px * pango::SCALE as f32) as i32).into(),
        0,
        glyph.len(),
    );
    lbl.set_attributes(Some(&attrs));
    if let Some(cls) = tone_fg_class(tone) {
        lbl.add_css_class(cls);
    }
    lbl
}

pub(crate) fn insert_pango_attr(
    attrs: &pango::AttrList,
    mut attr: pango::Attribute,
    start: usize,
    end: usize,
) {
    attr.set_start_index(start as u32);
    attr.set_end_index(end as u32);
    attrs.insert(attr);
}

pub(crate) fn parse_hex_u16(hex: &str) -> (u16, u16, u16) {
    let h = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if h.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        )
    {
        return (u16::from(r) * 257, u16::from(g) * 257, u16::from(b) * 257);
    }
    (0x8080, 0x8080, 0x8080)
}

fn parse_hex_rgb_f64(hex: &str) -> Option<Rgb> {
    let h = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some((
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    ))
}
