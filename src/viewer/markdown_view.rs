//! Native GTK4 Markdown + inline widget card renderer for `hey-computer-viewer`.
//!
//! Splits parsed [`markdown_reformed::Document`] blocks around `::widget[…]`
//! slots via [`markdown_reformed::claim_slots`], alternating
//! [`markdown_reformed_gtk4::render_block_slice`] and [`super::cards::build_card`],
//! and wires host callbacks for safe URL opening, clipboard code copy, bounded
//! snippet execution with persistent outputs, footnote jumps, reMarkable
//! reading-list actions, and allowlisted local image rendering.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::{gdk, glib, pango, prelude::*};
use hey_computer::copy;
use hey_computer::protocol::WidgetSpec;
use hey_computer::viewer_core::resolve_local_image_path;
use hey_computer::widget::tree::{Card, CardState};
use hey_computer::widget::{Ctx, expand};
use markdown_reformed::{Block, ParseOptions, claim_slots, parse_with, without_unfinished_slot};
use markdown_reformed_gtk4::{RenderHooks, RenderOptions, RenderSession, render_block_slice};

use super::cards::{CardCallbacks, CardRenderCtx, build_card};
use super::palette::WallpaperPalette;
use super::state::{CardRuntimeState, CodeRunOutput, CodeRunStatus, RemarkableState};
use super::theme::markdown_palette;

/// Reading-list heading keywords that unlock inline "Send to reMarkable" buttons.
const REMARKABLE_HEADING_KEYWORDS: &[&str] = &[
    "news",
    "headlines",
    "reading",
    "reads",
    "articles",
    "essays",
    "digest",
    "nachrichten",
    "lektüre",
    "lekture",
    "leseliste",
    "artikel",
];

/// Registry tracking live reMarkable buttons by URL so duplicate links stay synced.
pub type RemarkableButtonRegistry = Rc<RefCell<HashMap<String, Vec<glib::WeakRef<gtk4::Button>>>>>;

/// Shared map of live per-card interactive state handles keyed by `(turn_key, widget_id)`.
pub type CardStateMap = Rc<RefCell<HashMap<(String, String), Rc<RefCell<CardRuntimeState>>>>>;

/// Host callbacks wired into Markdown blocks (code copy/run, links, footnotes, reMarkable).
#[derive(Clone)]
pub struct MarkdownViewCallbacks {
    pub on_open_url: Rc<dyn Fn(String)>,
    pub on_copy_code: Rc<dyn Fn(String)>,
    pub on_run_code: Rc<dyn Fn(String, usize, String, String, gtk4::Box)>,
    pub on_code_followup: Rc<dyn Fn(String)>,
    pub on_code_dismiss: Rc<dyn Fn(String, usize)>,
    pub on_footnote: Rc<dyn Fn(String)>,
    pub on_send_remarkable: Rc<dyn Fn(String, Option<String>)>,
}

/// Parameters for rendering one conversation turn's Markdown and inline widget cards.
pub struct MarkdownTurnContext<'a> {
    pub turn_key: &'a str,
    pub turn_id: Option<u64>,
    pub markdown: &'a str,
    pub streaming: bool,
    pub widgets: &'a [WidgetSpec],
    pub superseded_cards: &'a HashSet<(String, String)>,
    pub answering: bool,
    pub drop_cap: bool,
    pub dark: bool,
    pub palette: Option<&'a WallpaperPalette>,
    pub assets_dir: &'a Path,
    pub vault_dir: Option<&'a Path>,
    pub find_query: Option<&'a str>,
    pub active_find_match: Option<usize>,
    pub find_offset: usize,
    pub remarkable_available: bool,
    pub remarkable_states: &'a HashMap<String, RemarkableState>,
    pub remarkable_buttons: RemarkableButtonRegistry,
    pub details_state: Rc<RefCell<HashMap<usize, bool>>>,
    pub code_outputs: &'a HashMap<usize, CodeRunOutput>,
    pub card_states: CardStateMap,
    pub card_callbacks: CardCallbacks,
    pub md_callbacks: MarkdownViewCallbacks,
}

/// Parameters for rendering plain note Markdown (Project Hub Notes & Linked Page Previews).
pub struct PlainMarkdownContext<'a> {
    pub scope_key: &'a str,
    pub dark: bool,
    pub palette: Option<&'a WallpaperPalette>,
    pub vault_dir: Option<&'a Path>,
    pub find_query: Option<&'a str>,
    pub active_find_match: Option<usize>,
    pub find_offset: usize,
    pub remarkable_available: bool,
    pub remarkable_states: &'a HashMap<String, RemarkableState>,
    pub remarkable_buttons: RemarkableButtonRegistry,
    pub details_state: Rc<RefCell<HashMap<usize, bool>>>,
    pub code_outputs: &'a HashMap<usize, CodeRunOutput>,
    pub md_callbacks: MarkdownViewCallbacks,
}

/// Decode a [`WidgetSpec`]'s pre-expanded `view` into a [`Card`], falling back to
/// pure local expansion when `view` is absent (e.g. older daemon or stored rows).
pub fn parse_widget_card(widget: &WidgetSpec) -> Card {
    if let Some(view) = &widget.view
        && let Ok(card) = serde_json::from_value::<Card>(view.clone())
    {
        return card;
    }
    expand(
        &widget.kind,
        &widget.title,
        &widget.data,
        Ctx {
            state: CardState::Active,
            automated: false,
            enacts_plan: false,
        },
    )
    .card
}

/// Return whether any active heading above a list item names a reading/news section.
pub fn is_reading_list_heading(headings: &[String]) -> bool {
    headings.iter().any(|h| {
        let lower = h.to_lowercase();
        REMARKABLE_HEADING_KEYWORDS
            .iter()
            .any(|kw| lower.contains(kw))
    })
}

/// Apply visual label, CSS tone class, and sensitivity for a reMarkable button.
pub fn apply_remarkable_button_state(btn: &gtk4::Button, state: RemarkableState) {
    btn.remove_css_class("hc-sent");
    btn.remove_css_class("hc-err");
    match state {
        RemarkableState::Idle => {
            btn.set_label("reMarkable");
            btn.set_sensitive(true);
        }
        RemarkableState::Sending => {
            btn.set_label("Sending…");
            btn.set_sensitive(false);
        }
        RemarkableState::Sent => {
            btn.set_label("Sent ✓");
            btn.add_css_class("hc-sent");
            btn.set_sensitive(false);
        }
        RemarkableState::Error => {
            btn.set_label("Retry");
            btn.add_css_class("hc-err");
            btn.set_sensitive(true);
        }
    }
}

/// Synchronize all live reMarkable buttons targeting `url` across the active view.
pub fn update_remarkable_buttons(
    registry: &RemarkableButtonRegistry,
    url: &str,
    state: RemarkableState,
) {
    let mut map = registry.borrow_mut();
    if let Some(list) = map.get_mut(url) {
        list.retain(|weak| {
            if let Some(btn) = weak.upgrade() {
                apply_remarkable_button_state(&btn, state);
                true
            } else {
                false
            }
        });
    }
}

/// Remove every child widget from a [`gtk4::Box`].
pub fn clear_box(container: &gtk4::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// Render a turn's Markdown interleaved with its inline widget cards into `container`.
pub fn render_turn_markdown_and_cards(
    container: &gtk4::Box,
    ctx: MarkdownTurnContext<'_>,
) -> RenderSession {
    let source = if ctx.streaming {
        without_unfinished_slot(ctx.markdown)
    } else {
        ctx.markdown
    };

    let parse_options = ParseOptions {
        local_images: true,
        ..ParseOptions::default()
    };
    let doc = parse_with(source, parse_options);

    let targets: Vec<&str> = doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::WidgetSlot { target } => Some(target.as_str()),
            _ => None,
        })
        .collect();
    let widget_names: Vec<(&str, &str)> = ctx
        .widgets
        .iter()
        .map(|w| (w.name(), w.kind.as_str()))
        .collect();
    let claims = claim_slots(&targets, &widget_names);

    let options = RenderOptions {
        base_rem: 16.0,
        max_width: 720,
        max_image_height: 440.0,
        justify: true,
        drop_cap: ctx.drop_cap,
        selectable: true,
        code_toolbar: true,
        code_runnable: true,
        find_query: ctx.find_query.map(ToString::to_string),
        active_find_match: ctx.active_find_match,
        parse_options,
        palette: markdown_palette(ctx.palette, ctx.dark),
    };

    let hooks = build_render_hooks(
        ctx.turn_key,
        ctx.vault_dir,
        ctx.remarkable_available,
        ctx.remarkable_states,
        &ctx.remarkable_buttons,
        Rc::clone(&ctx.details_state),
        &ctx.md_callbacks,
        options.max_width,
        options.max_image_height,
    );

    let mut session = RenderSession::new();
    session.find_count = ctx.find_offset;

    let mut slice_start = 0usize;
    let mut slot_cursor = 0usize;
    for (idx, block) in doc.blocks.iter().enumerate() {
        if matches!(block, Block::WidgetSlot { .. }) {
            if slice_start < idx {
                render_block_slice(
                    container,
                    &doc.blocks[slice_start..idx],
                    source,
                    &options,
                    &hooks,
                    &mut session,
                );
            }
            if let Some(Some(widget_idx)) = claims.slots.get(slot_cursor)
                && let Some(widget) = ctx.widgets.get(*widget_idx)
            {
                let card_widget = build_widget_card_for_turn(&ctx, widget);
                container.append(&card_widget);
            }
            slot_cursor += 1;
            slice_start = idx + 1;
        }
    }

    if slice_start < doc.blocks.len() {
        render_block_slice(
            container,
            &doc.blocks[slice_start..],
            source,
            &options,
            &hooks,
            &mut session,
        );
    }

    for widget_idx in claims.unplaced {
        if let Some(widget) = ctx.widgets.get(widget_idx) {
            let card_widget = build_widget_card_for_turn(&ctx, widget);
            container.append(&card_widget);
        }
    }

    reattach_code_outputs(ctx.turn_key, &session, ctx.code_outputs, &ctx.md_callbacks);

    session
}

/// Render plain Obsidian/note Markdown (Project Hub Notes, Linked Page Previews)
/// without widget slots, with code Copy/Run, reMarkable links, and local image support.
pub fn render_plain_markdown(
    container: &gtk4::Box,
    markdown: &str,
    ctx: PlainMarkdownContext<'_>,
) -> RenderSession {
    let parse_options = ParseOptions::notes();
    let doc = parse_with(markdown, parse_options);

    let options = RenderOptions {
        base_rem: 15.2,
        max_width: 700,
        max_image_height: 420.0,
        justify: true,
        drop_cap: false,
        selectable: true,
        code_toolbar: true,
        code_runnable: true,
        find_query: ctx.find_query.map(ToString::to_string),
        active_find_match: ctx.active_find_match,
        parse_options,
        palette: markdown_palette(ctx.palette, ctx.dark),
    };

    let hooks = build_render_hooks(
        ctx.scope_key,
        ctx.vault_dir,
        ctx.remarkable_available,
        ctx.remarkable_states,
        &ctx.remarkable_buttons,
        Rc::clone(&ctx.details_state),
        &ctx.md_callbacks,
        options.max_width,
        options.max_image_height,
    );

    let mut session = RenderSession::new();
    session.find_count = ctx.find_offset;
    render_block_slice(
        container,
        &doc.blocks,
        markdown,
        &options,
        &hooks,
        &mut session,
    );
    reattach_code_outputs(ctx.scope_key, &session, ctx.code_outputs, &ctx.md_callbacks);
    session
}

fn build_widget_card_for_turn(ctx: &MarkdownTurnContext<'_>, widget: &WidgetSpec) -> gtk4::Widget {
    let key = (ctx.turn_key.to_string(), widget.id.clone());
    let card_state = {
        let mut map = ctx.card_states.borrow_mut();
        let entry = map
            .entry(key.clone())
            .or_insert_with(|| Rc::new(RefCell::new(CardRuntimeState::default())));
        let card = parse_widget_card(widget);
        entry.borrow_mut().seed_from_card(&card);
        Rc::clone(entry)
    };
    let superseded = ctx.superseded_cards.contains(&key);
    build_card(CardRenderCtx {
        turn_key: ctx.turn_key,
        turn_id: ctx.turn_id,
        widget,
        superseded,
        answering: ctx.answering,
        dark: ctx.dark,
        assets_dir: ctx.assets_dir,
        state: card_state,
        callbacks: ctx.card_callbacks.clone(),
    })
}

#[allow(clippy::too_many_arguments)]
fn build_render_hooks(
    scope_key: &str,
    vault_dir: Option<&Path>,
    remarkable_available: bool,
    remarkable_states: &HashMap<String, RemarkableState>,
    remarkable_buttons: &RemarkableButtonRegistry,
    details_state: Rc<RefCell<HashMap<usize, bool>>>,
    callbacks: &MarkdownViewCallbacks,
    max_width: i32,
    max_image_height: f64,
) -> RenderHooks {
    let on_open_url = {
        let cb = Rc::clone(&callbacks.on_open_url);
        Rc::new(move |url: &str| {
            let trimmed = url.trim();
            if trimmed.starts_with("https://")
                || trimmed.starts_with("http://")
                || trimmed.starts_with("mailto:")
            {
                cb(trimmed.to_string());
            }
        })
    };

    let on_copy_code = {
        let cb = Rc::clone(&callbacks.on_copy_code);
        Rc::new(move |code: &str| cb(code.to_string()))
    };

    let on_run_code = {
        let cb = Rc::clone(&callbacks.on_run_code);
        let key_owned = scope_key.to_string();
        Rc::new(
            move |code_index: usize, lang: &str, raw_code: &str, output_box: &gtk4::Box| {
                cb(
                    key_owned.clone(),
                    code_index,
                    lang.to_string(),
                    raw_code.to_string(),
                    output_box.clone(),
                );
            },
        )
    };

    let on_footnote = {
        let cb = Rc::clone(&callbacks.on_footnote);
        Rc::new(move |label: &str| cb(label.to_string()))
    };

    let on_link_action = if remarkable_available {
        let states_snapshot = remarkable_states.clone();
        let registry = Rc::clone(remarkable_buttons);
        let on_send = Rc::clone(&callbacks.on_send_remarkable);
        Some(Rc::new(move |url: &str, headings: &[String]| {
            let trimmed = url.trim();
            if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
                return None;
            }
            if !is_reading_list_heading(headings) {
                return None;
            }
            let btn = gtk4::Button::builder()
                .css_classes(["hc-remarkable-btn"])
                .focusable(false)
                .tooltip_text("Send article to reMarkable")
                .build();
            let current = states_snapshot
                .get(trimmed)
                .copied()
                .unwrap_or(RemarkableState::Idle);
            apply_remarkable_button_state(&btn, current);
            registry
                .borrow_mut()
                .entry(trimmed.to_string())
                .or_default()
                .push(btn.downgrade());
            let url_owned = trimmed.to_string();
            let send_cb = Rc::clone(&on_send);
            btn.connect_clicked(move |_| {
                send_cb(url_owned.clone(), None);
            });
            Some(btn.upcast::<gtk4::Widget>())
        }) as markdown_reformed_gtk4::LinkActionCallback)
    } else {
        None
    };

    let resolve_image = {
        let vault_owned: Option<PathBuf> = vault_dir.map(Path::to_path_buf);
        let home_owned: Option<PathBuf> = dirs::home_dir();
        Rc::new(
            move |target: &str, remote: bool, holder: &gtk4::Box| -> bool {
                // Strictly enforce Hey Computer's zero-unsolicited-network-fetch policy:
                // remote Markdown images remain disarmed clickable chips.
                if remote {
                    return false;
                }
                let Some((canon_path, _mime)) =
                    resolve_local_image_path(target, vault_owned.as_deref(), home_owned.as_deref())
                else {
                    return false;
                };
                let Ok(texture) = gdk::Texture::from_filename(&canon_path) else {
                    return false;
                };
                let tw = f64::from(texture.width().max(1));
                let th = f64::from(texture.height().max(1));
                let max_w = f64::from(max_width.max(120));
                let scale = (max_w / tw).min(max_image_height / th).min(1.0);
                let target_h = (th * scale).round().max(24.0) as i32;

                let pic = gtk4::Picture::for_paintable(&texture);
                pic.add_css_class("md-image-frame");
                pic.set_can_shrink(true);
                pic.set_content_fit(gtk4::ContentFit::ScaleDown);
                pic.set_size_request(-1, target_h);
                holder.append(&pic);
                true
            },
        )
    };

    RenderHooks {
        on_open_url: Some(on_open_url),
        on_copy_code: Some(on_copy_code),
        on_run_code: Some(on_run_code),
        on_footnote: Some(on_footnote),
        on_link_action,
        resolve_image: Some(resolve_image),
        details_state,
    }
}

fn reattach_code_outputs(
    scope_key: &str,
    session: &RenderSession,
    code_outputs: &HashMap<usize, CodeRunOutput>,
    callbacks: &MarkdownViewCallbacks,
) {
    for (code_idx, output) in code_outputs {
        if let Some(output_box) = session.code_outputs.get(code_idx) {
            let on_followup = Rc::clone(&callbacks.on_code_followup);
            let dismiss_cb = Rc::clone(&callbacks.on_code_dismiss);
            let key_owned = scope_key.to_string();
            let idx = *code_idx;
            let out_clone = output_box.clone();
            render_code_output_box(
                output_box,
                output,
                on_followup,
                Rc::new(move || {
                    clear_box(&out_clone);
                    out_clone.set_visible(false);
                    dismiss_cb(key_owned.clone(), idx);
                }),
            );
        }
    }
}

/// Populate a `.md-code-output` box with live snippet execution status, duration,
/// stdout/stderr streams, `"Ask Follow-up with Output"`, and dismiss controls.
pub fn render_code_output_box(
    output_box: &gtk4::Box,
    output: &CodeRunOutput,
    on_followup: Rc<dyn Fn(String)>,
    on_dismiss: Rc<dyn Fn()>,
) {
    clear_box(output_box);
    output_box.set_visible(true);
    output_box.set_spacing(8);

    let header = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();

    let (status_label, tone_class) = match output.status {
        CodeRunStatus::Running => ("Running…".to_string(), "hc-tone-accent"),
        CodeRunStatus::Exited(0) => ("exit 0".to_string(), "hc-tone-good"),
        CodeRunStatus::Exited(code) => (format!("exit {code}"), "hc-tone-bad"),
        CodeRunStatus::Denied => ("Denied".to_string(), "hc-tone-bad"),
        CodeRunStatus::TimedOut => ("Timed out".to_string(), "hc-tone-bad"),
        CodeRunStatus::Cancelled => ("Cancelled".to_string(), "hc-tone-warn"),
        CodeRunStatus::Failed => ("Failed".to_string(), "hc-tone-bad"),
    };

    let badge = gtk4::Label::builder()
        .label(&status_label)
        .css_classes(["hc-card-badge", tone_class])
        .build();
    header.append(&badge);

    if let Some(ms) = output.duration_ms {
        let dur_text = if ms >= 1000 {
            format!("{:.2}s", ms as f64 / 1000.0)
        } else {
            format!("{ms}ms")
        };
        let dur = gtk4::Label::builder()
            .label(&dur_text)
            .css_classes(["hc-meta-text"])
            .build();
        header.append(&dur);
    }

    let spacer = gtk4::Box::builder().hexpand(true).build();
    header.append(&spacer);

    if output.status != CodeRunStatus::Running {
        let followup_prompt = format_code_output_followup(output);
        let followup_btn = gtk4::Button::builder()
            .label("Ask Follow-up with Output")
            .css_classes(["md-code-btn"])
            .focusable(false)
            .build();
        followup_btn.connect_clicked(move |_| {
            on_followup(followup_prompt.clone());
        });
        header.append(&followup_btn);
    }

    let dismiss_btn = gtk4::Button::builder()
        .label("×")
        .css_classes(["md-code-btn"])
        .focusable(false)
        .tooltip_text("Dismiss output")
        .build();
    dismiss_btn.connect_clicked(move |_| on_dismiss());
    header.append(&dismiss_btn);

    output_box.append(&header);

    if output.status == CodeRunStatus::Running {
        let running_lbl = gtk4::Label::builder()
            .label(format!("Executing {} snippet…", output.lang))
            .xalign(0.0)
            .css_classes(["hc-meta-text"])
            .build();
        output_box.append(&running_lbl);
        return;
    }

    let body = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .build();

    let mut has_stream = false;
    if !output.stdout.is_empty() {
        has_stream = true;
        let out_lbl = gtk4::Label::builder()
            .label(&output.stdout)
            .xalign(0.0)
            .selectable(true)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["md-code-text"])
            .build();
        body.append(&out_lbl);
    }

    if !output.stderr.is_empty() {
        has_stream = true;
        let err_lbl = gtk4::Label::builder()
            .label(&output.stderr)
            .xalign(0.0)
            .selectable(true)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["md-code-text", "hc-tone-bad-fg"])
            .build();
        body.append(&err_lbl);
    }

    if let Some(note) = output.note.as_deref().filter(|s| !s.trim().is_empty()) {
        has_stream = true;
        let note_lbl = gtk4::Label::builder()
            .label(note)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["hc-meta-text"])
            .build();
        body.append(&note_lbl);
    }

    if !has_stream {
        let empty_lbl = gtk4::Label::builder()
            .label(&copy::shared().turn.no_output)
            .xalign(0.0)
            .css_classes(["hc-meta-text"])
            .build();
        body.append(&empty_lbl);
    }

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .max_content_height(260)
        .propagate_natural_height(true)
        .child(&body)
        .build();
    output_box.append(&scroll);
}

fn format_code_output_followup(output: &CodeRunOutput) -> String {
    let code = match output.status {
        CodeRunStatus::Exited(c) => c,
        CodeRunStatus::TimedOut => 124,
        CodeRunStatus::Denied => 126,
        CodeRunStatus::Cancelled => 130,
        CodeRunStatus::Failed | CodeRunStatus::Running => 1,
    };
    let mut combined = String::new();
    if !output.stdout.is_empty() {
        combined.push_str(&output.stdout);
    }
    if !output.stderr.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str("[stderr]\n");
        combined.push_str(&output.stderr);
    }
    if combined.trim().is_empty() {
        combined = copy::shared().turn.no_output.clone();
    }
    if combined.chars().count() > 8000 {
        let clipped: String = combined.chars().take(8000).collect();
        combined = format!("{clipped}\n… [truncated]");
    }
    format!(
        "Analyze this command output (exit {code}) and suggest next steps:\n\n```text\n{}\n```",
        combined.trim_end()
    )
}
