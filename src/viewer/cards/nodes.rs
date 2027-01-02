//! Exhaustive GTK4 Material Design 3 Expressive node renderer for all [`Node`] variants.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::widget::tree::{
    Action, Answer, Aspect, DiffLine, DiffOp, InputValue, Node, Page, PeopleGroup, Portion, Run,
    TextRole, Tone,
};
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use markdown_reformed::colors as code_colors;
use markdown_reformed::highlight::highlight_lines;

use super::super::icons::{Sign, SignIcon};
use super::super::motion;
use super::{
    CardEnv, charts, cover, icon_glyph, insert_pango_attr, is_safe_image_url, is_safe_url,
    make_icon_label, parse_hex_u16, snap_slider_value, tone_badge_class, tone_fg_class,
    widget_token_to_reformed,
};

/// Build a native GTK4 widget for any declarative [`Node`].
pub(crate) fn build_node(env: &Rc<CardEnv>, node: &Node) -> gtk4::Widget {
    match node {
        Node::Section { title, children } => build_section(env, title.as_deref(), children),
        Node::Row { children } => build_row(env, children),
        Node::Grid { children } => build_grid(env, children),
        Node::List { numbered, children } => build_list(env, *numbered, children),
        Node::Split { children } => build_split(env, children),
        Node::Disclosure {
            title,
            open,
            children,
        } => build_disclosure(env, title, *open, children),
        Node::Divider {} => gtk4::Box::builder()
            .css_classes(["hc-card-divider"])
            .height_request(1)
            .hexpand(true)
            .build()
            .upcast(),
        Node::Unknown { children } => build_unknown(env, children),
        Node::Item {
            title,
            subtitle,
            meta,
            icon,
            tone,
            url,
            name,
            checked,
            portion,
            action,
            children,
        } => build_item(
            env,
            ItemSpec {
                title,
                subtitle: subtitle.as_deref(),
                meta: meta.as_deref(),
                icon: *icon,
                tone: *tone,
                url: url.as_deref(),
                name: name.as_deref(),
                checked: *checked,
                portion: portion.as_ref(),
                action: action.as_ref(),
                children,
            },
        ),
        Node::Text { text, role, tone } => build_text(text, *role, *tone),
        Node::Badge { text, tone, icon } => build_badge(text, *tone, *icon),
        Node::Code { lang, text, lines } => build_code(env, lang.as_deref(), text, lines),
        Node::Diff {
            lang,
            before,
            after,
            lines,
        } => build_diff(env, lang.as_deref(), before, after, lines),
        Node::Progress { value, max, label } => build_progress(*value, *max, label.as_deref()),
        Node::Image { url, alt, aspect } => build_image(env, url, alt, *aspect),
        Node::Count { of, label } => build_count(env, of, label),
        Node::Button {
            name,
            label,
            tone,
            icon,
            action,
        } => build_button(env, name, label, *tone, *icon, action.as_ref()),
        Node::Toggle {
            name,
            label,
            checked,
            action,
        } => build_toggle(env, name, label, *checked, action.as_ref()),
        Node::Slider {
            name,
            label,
            min,
            max,
            step,
            value,
            unit,
            action,
        } => build_slider(
            env,
            SliderSpec {
                name,
                label,
                min: *min,
                max: *max,
                step: *step,
                value: *value,
                unit: unit.as_deref(),
                action: action.as_ref(),
            },
        ),
        Node::Choice {
            name,
            label,
            value,
            action,
            children,
        } => build_choice(
            env,
            name,
            label,
            value.as_deref(),
            action.as_ref(),
            children,
        ),
        Node::Opt { label, .. } => build_badge(label, Tone::Neutral, None),
        Node::Field {
            name,
            label,
            value,
            action,
        } => build_field(env, name, label, value.as_deref(), action.as_ref()),
        Node::Stepper {
            name,
            label,
            value,
            min,
            max,
            texts,
            ..
        } => build_stepper(env, name, label, *value, *min, *max, texts),
        Node::Cover { cover: cov, .. } => cover::build_cover(env, cov, false),
        Node::Course {
            per,
            amount_label,
            extra_label,
            current,
            points,
            ..
        } => charts::build_course(
            env,
            *per,
            amount_label.as_deref(),
            extra_label.as_deref(),
            *current,
            points,
        ),
        Node::Agenda { entries, .. } => charts::build_agenda(env, entries),
        Node::People { groups, .. } => build_people(groups),
        Node::Pages { current, pages, .. } => build_pages(env, *current, pages),
    }
}

/// What is one row of a list, and joins the rows next to it.
fn is_row(node: &Node) -> bool {
    matches!(
        node,
        Node::Item { .. }
            | Node::Toggle { .. }
            | Node::Slider { .. }
            | Node::Choice { .. }
            | Node::Field { .. }
            | Node::Stepper { .. }
    )
}

/// Puts nodes below each other. Rows that follow each other are one block: they
/// stand close, and only its ends are round.
pub(crate) fn append_nodes(env: &Rc<CardEnv>, column: &gtk4::Box, nodes: &[Node]) {
    let mut block: Option<gtk4::Box> = None;
    for node in nodes {
        let widget = build_node(env, node);
        if is_row(node) {
            block
                .get_or_insert_with(|| {
                    let rows = rows_box();
                    column.append(&rows);
                    rows
                })
                .append(&widget);
        } else {
            block = None;
            column.append(&widget);
        }
    }
}

fn rows_box() -> gtk4::Box {
    gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .css_classes(["hc-card-rows"])
        .hexpand(true)
        .build()
}

fn build_section(env: &Rc<CardEnv>, title: Option<&str>, children: &[Node]) -> gtk4::Widget {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .hexpand(true)
        .build();
    let mut children = children;
    if let Some(t) = title.filter(|s| !s.is_empty()) {
        let head = gtk4::Box::builder()
            .spacing(12)
            .css_classes(["hc-card-section-head"])
            .build();
        let label = gtk4::Label::builder()
            .label(t)
            .css_classes(["hc-card-section-title"])
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .build();
        head.append(&label);
        // What scales the whole section stands in its heading, where its own
        // name would say the same again
        if let Some((
            Node::Stepper {
                name,
                value,
                min,
                max,
                texts,
                ..
            },
            rest,
        )) = children.split_first()
        {
            head.append(&build_stepper_buttons(env, name, *value, *min, *max, texts));
            // Else the narrow column of a split breaks it in the middle
            label.set_wrap(false);
            children = rest;
        }
        col.append(&head);
    }
    append_nodes(env, &col, children);
    col.upcast()
}

fn build_row(env: &Rc<CardEnv>, children: &[Node]) -> gtk4::Widget {
    let needs_expand_box = children.len() <= 2
        && children.iter().any(|c| {
            matches!(
                c,
                Node::Slider { .. }
                    | Node::Field { .. }
                    | Node::Progress { .. }
                    | Node::Section { .. }
                    | Node::List { .. }
                    | Node::Course { .. }
                    | Node::Agenda { .. }
            )
        });
    if needs_expand_box {
        let hbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .hexpand(true)
            .build();
        for child in children {
            let w = build_node(env, child);
            w.set_hexpand(true);
            hbox.append(&w);
        }
        return hbox.upcast();
    }

    let flow = gtk4::FlowBox::new();
    flow.set_selection_mode(gtk4::SelectionMode::None);
    flow.set_column_spacing(8);
    flow.set_row_spacing(8);
    flow.set_homogeneous(false);
    flow.set_activate_on_single_click(false);
    flow.set_max_children_per_line(12);
    flow.set_halign(gtk4::Align::Start);
    for child in children {
        let w = build_node(env, child);
        flow.insert(&w, -1);
        if let Some(fbc) = w.parent().and_downcast::<gtk4::FlowBoxChild>() {
            fbc.set_focusable(false);
        }
    }
    flow.upcast()
}

fn build_grid(env: &Rc<CardEnv>, children: &[Node]) -> gtk4::Widget {
    let grid = gtk4::Grid::builder()
        .column_homogeneous(true)
        .column_spacing(16)
        .row_spacing(20)
        .hexpand(true)
        .build();
    for (idx, child) in children.iter().enumerate() {
        let w = build_node(env, child);
        w.set_hexpand(true);
        grid.attach(&w, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
    }
    grid.upcast()
}

fn build_list(env: &Rc<CardEnv>, numbered: bool, children: &[Node]) -> gtk4::Widget {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .hexpand(true)
        .build();
    if !numbered {
        append_nodes(env, &col, children);
        return col.upcast();
    }
    let rows = rows_box();
    for (idx, child) in children.iter().enumerate() {
        let row = gtk4::Box::builder()
            .spacing(16)
            .css_classes(["hc-card-item", "hc-card-step"])
            .hexpand(true)
            .build();
        row.append(
            &gtk4::Label::builder()
                .label((idx + 1).to_string())
                .css_classes(["hc-card-step-num"])
                .valign(gtk4::Align::Start)
                .build(),
        );
        let body = build_node(env, child);
        body.set_hexpand(true);
        row.append(&body);
        rows.append(&row);
    }
    rows.upcast()
}

fn build_split(env: &Rc<CardEnv>, children: &[Node]) -> gtk4::Widget {
    let hbox = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(24)
        .hexpand(true)
        .build();
    for (idx, child) in children.iter().enumerate() {
        let w = build_node(env, child);
        if idx == 0 {
            w.set_hexpand(false);
            w.set_valign(gtk4::Align::Start);
        } else {
            w.set_hexpand(true);
        }
        hbox.append(&w);
    }
    hbox.upcast()
}

fn build_disclosure(env: &Rc<CardEnv>, title: &str, open: bool, children: &[Node]) -> gtk4::Widget {
    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .hexpand(true)
        .build();

    let is_open = Rc::new(Cell::new(open));
    let header_lbl = gtk4::Label::builder()
        .label(title)
        .css_classes(["hc-card-item-title"])
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .hexpand(true)
        .build();

    let header_btn = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .css_classes(["hc-card-more"])
        .spacing(8)
        .hexpand(true)
        .build();
    header_btn.set_cursor_from_name(Some("pointer"));
    header_btn.append(&header_lbl);
    let arrow = SignIcon::new(Sign::Down, 20);
    arrow.add_css_class("hc-steps-arrow");
    header_btn.append(&arrow);
    if open {
        header_btn.add_css_class("hc-open");
    }

    let body = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .build();
    append_nodes(env, &body, children);

    let revealer = gtk4::Revealer::new();
    revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    revealer.set_transition_duration(motion::sped_up(160));
    revealer.set_reveal_child(open);
    revealer.set_child(Some(&body));

    let rev_c = revealer.clone();
    let header_c = header_btn.clone();
    let open_c = Rc::clone(&is_open);
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    click.connect_released(move |_, _, _, _| {
        let now = !open_c.get();
        open_c.set(now);
        if now {
            header_c.add_css_class("hc-open");
        } else {
            header_c.remove_css_class("hc-open");
        }
        rev_c.set_reveal_child(now);
    });
    header_btn.add_controller(click);

    outer.append(&header_btn);
    outer.append(&revealer);
    outer.upcast()
}

fn build_unknown(env: &Rc<CardEnv>, children: &[Node]) -> gtk4::Widget {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .build();
    if children.is_empty() {
        col.set_visible(false);
    } else {
        append_nodes(env, &col, children);
    }
    col.upcast()
}

struct ItemSpec<'a> {
    title: &'a str,
    subtitle: Option<&'a str>,
    meta: Option<&'a str>,
    icon: Option<crate::widget::tree::Icon>,
    tone: Tone,
    url: Option<&'a str>,
    name: Option<&'a str>,
    checked: Option<bool>,
    portion: Option<&'a Portion>,
    action: Option<&'a Action>,
    children: &'a [Node],
}

fn build_item(env: &Rc<CardEnv>, spec: ItemSpec<'_>) -> gtk4::Widget {
    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(6)
        .css_classes(["hc-card-item"])
        .hexpand(true)
        .build();

    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(14)
        .valign(gtk4::Align::Center)
        .hexpand(true)
        .build();

    // Interactive tickbox when `name` + `checked` are both present.
    if let (Some(ctrl_name), Some(default_checked)) = (spec.name, spec.checked) {
        let initial = match env.state.borrow().values.get(ctrl_name) {
            Some(InputValue::Bool(v)) => *v,
            _ => default_checked,
        };
        let check = gtk4::CheckButton::new();
        check.set_active(initial);
        check.set_valign(gtk4::Align::Center);
        let enabled = !env.inputs_locked()
            && spec
                .action
                .is_none_or(|act| env.can_fire_action(act, false));
        check.set_sensitive(enabled);

        let env_c = Rc::clone(env);
        let name_owned = ctrl_name.to_string();
        let action_owned = spec.action.cloned();
        check.connect_toggled(move |cb| {
            let now = cb.is_active();
            env_c
                .state
                .borrow_mut()
                .values
                .insert(name_owned.clone(), InputValue::Bool(now));
            env_c.refresh_counts();
            if let Some(act) = &action_owned {
                env_c.fire_action(&name_owned, act, false);
            } else {
                (env_c.callbacks.on_local_change)();
            }
        });
        row.append(&check);
    }

    let mut indent = 0;
    // Optional semantic icon glyph.
    if let Some(ic) = spec.icon
        && !icon_glyph(ic).is_empty()
    {
        let icon = make_icon_label(ic, spec.tone, 22.0);
        icon.add_css_class("hc-card-icon");
        icon.set_valign(gtk4::Align::Start);
        row.append(&icon);
        // Below the title, not below the icon
        indent = icon.width_request() + 14;
    }

    // Optional Portion (scaled live by linked Stepper).
    if let Some(portion) = spec.portion {
        let initial_text = env
            .state
            .borrow()
            .format_portion(&env.card, portion)
            .unwrap_or_default();
        let portion_lbl = gtk4::Label::builder()
            .label(portion_markup(&initial_text))
            .use_markup(true)
            .css_classes(["hc-card-portion"])
            .xalign(1.0)
            .valign(gtk4::Align::Center)
            .build();
        let env_c = Rc::clone(env);
        let portion_owned = portion.clone();
        let lbl_c = portion_lbl.clone();
        env.register_portion_updater(Box::new(move || {
            let txt = env_c
                .state
                .borrow()
                .format_portion(&env_c.card, &portion_owned)
                .unwrap_or_default();
            lbl_c.set_label(&portion_markup(&txt));
        }));
        row.append(&portion_lbl);
    }

    // Title + optional subtitle column.
    let mid = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();

    let safe_url = spec.url.filter(|u| is_safe_url(u));
    let title_lbl = gtk4::Label::builder()
        .label(spec.title)
        .css_classes(["hc-card-item-title"])
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .selectable(safe_url.is_none())
        .build();
    if let Some(cls) = tone_fg_class(spec.tone) {
        title_lbl.add_css_class(cls);
    }
    if let Some(u) = safe_url {
        if spec.tone == Tone::Neutral {
            title_lbl.add_css_class("hc-tone-accent-fg");
        }
        let attrs = pango::AttrList::new();
        insert_pango_attr(
            &attrs,
            pango::AttrInt::new_underline(pango::Underline::Single).into(),
            0,
            spec.title.len(),
        );
        title_lbl.set_attributes(Some(&attrs));
        title_lbl.set_cursor_from_name(Some("pointer"));
        let cb = Rc::clone(&env.callbacks.on_open_url);
        let url_owned = u.to_string();
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        click.connect_released(move |_, _, _, _| cb(url_owned.clone()));
        title_lbl.add_controller(click);
    }
    mid.append(&title_lbl);

    if let Some(sub) = spec.subtitle.filter(|s| !s.is_empty()) {
        mid.append(
            &gtk4::Label::builder()
                .label(sub)
                .css_classes(["hc-card-item-sub"])
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .selectable(true)
                .build(),
        );
    }
    row.append(&mid);

    // Trailing `meta` is omitted whenever `portion` is present (per `tree.rs` spec).
    if spec.portion.is_none()
        && let Some(meta) = spec.meta.filter(|s| !s.is_empty())
    {
        row.append(
            &gtk4::Label::builder()
                .label(meta)
                .css_classes(["hc-card-item-meta"])
                .xalign(1.0)
                .valign(gtk4::Align::Center)
                .selectable(true)
                .build(),
        );
    }

    outer.append(&row);

    // Nested children (render compact badge rows horizontally when all children are badges).
    if !spec.children.is_empty() {
        let all_badges = spec
            .children
            .iter()
            .all(|c| matches!(c, Node::Badge { .. }));
        if all_badges {
            let flow = gtk4::FlowBox::new();
            flow.set_selection_mode(gtk4::SelectionMode::None);
            flow.set_column_spacing(6);
            flow.set_row_spacing(6);
            flow.set_activate_on_single_click(false);
            flow.set_margin_start(indent);
            for child in spec.children {
                let w = build_node(env, child);
                flow.insert(&w, -1);
                if let Some(fbc) = w.parent().and_downcast::<gtk4::FlowBoxChild>() {
                    fbc.set_focusable(false);
                }
            }
            outer.append(&flow);
        } else {
            let nested = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(6)
                .margin_start(indent)
                .build();
            append_nodes(env, &nested, spec.children);
            outer.append(&nested);
        }
    }

    outer.upcast()
}

/// The amount is what the eye looks for, its unit is not.
fn portion_markup(text: &str) -> String {
    let (amount, unit) = text.split_once(' ').unwrap_or((text, ""));
    let amount = glib::markup_escape_text(amount);
    if unit.is_empty() {
        return format!("<b>{amount}</b>");
    }
    let unit = glib::markup_escape_text(unit);
    format!("<b>{amount}</b> <span alpha=\"75%\">{unit}</span>")
}

fn build_text(text: &str, role: TextRole, tone: Tone) -> gtk4::Widget {
    let role_cls = match role {
        TextRole::Lead => "hc-card-text-lead",
        TextRole::Body => "hc-card-text-body",
        TextRole::Note => "hc-card-text-note",
        TextRole::Quote => "hc-card-text-quote",
    };
    let lbl = gtk4::Label::builder()
        .label(text)
        .css_classes([role_cls])
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .selectable(true)
        .build();
    if let Some(cls) = tone_fg_class(tone) {
        lbl.add_css_class(cls);
    }
    lbl.upcast()
}

pub(crate) fn build_badge(
    text: &str,
    tone: Tone,
    icon: Option<crate::widget::tree::Icon>,
) -> gtk4::Widget {
    let pill = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(5)
        .css_classes(["hc-card-badge"])
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .build();
    if let Some(cls) = tone_badge_class(tone) {
        pill.add_css_class(cls);
    }
    if let Some(ic) = icon
        && !icon_glyph(ic).is_empty()
    {
        pill.append(&make_icon_label(ic, Tone::Neutral, 16.0));
    } else if let Some(sign) = match tone {
        Tone::Good => Some(Sign::Done),
        Tone::Bad | Tone::Warn => Some(Sign::Alert),
        Tone::Accent | Tone::Neutral => None,
    } {
        pill.append(&SignIcon::new(sign, 16));
    }
    pill.append(&gtk4::Label::builder().label(text).build());
    pill.upcast()
}

fn build_code(
    env: &Rc<CardEnv>,
    lang: Option<&str>,
    raw_text: &str,
    lines: &[Vec<Run>],
) -> gtk4::Widget {
    let owned_lines: Vec<Vec<Run>> = if lines.is_empty() && !raw_text.is_empty() {
        highlight_lines(raw_text, lang.unwrap_or(""))
            .into_iter()
            .map(|line| {
                line.into_iter()
                    .map(|run| Run {
                        token: run.token.into(),
                        text: run.text,
                    })
                    .collect()
            })
            .collect()
    } else {
        Vec::new()
    };
    let effective = if lines.is_empty() {
        owned_lines.as_slice()
    } else {
        lines
    };

    let mut full = String::new();
    let attrs = pango::AttrList::new();
    for (idx, line) in effective.iter().enumerate() {
        if idx > 0 {
            full.push('\n');
        }
        push_colored_runs(&mut full, &attrs, line, env.dark);
    }

    let lbl = gtk4::Label::builder()
        .label(&full)
        .xalign(0.0)
        .yalign(0.0)
        .selectable(true)
        .build();
    lbl.set_attributes(Some(&attrs));

    wrap_code_scroll(lang, lbl)
}

fn build_diff(
    env: &Rc<CardEnv>,
    lang: Option<&str>,
    before: &str,
    after: &str,
    lines: &[DiffLine],
) -> gtk4::Widget {
    let synthesized: Vec<DiffLine> =
        if lines.is_empty() && (!before.is_empty() || !after.is_empty()) {
            let mut out = Vec::new();
            let lang_str = lang.unwrap_or("");
            for (op, src) in [(DiffOp::Del, before), (DiffOp::Add, after)] {
                if src.is_empty() {
                    continue;
                }
                for line in highlight_lines(src, lang_str) {
                    out.push(DiffLine {
                        op,
                        runs: line
                            .into_iter()
                            .map(|r| Run {
                                token: r.token.into(),
                                text: r.text,
                            })
                            .collect(),
                    });
                }
            }
            out
        } else {
            Vec::new()
        };
    let effective = if lines.is_empty() {
        synthesized.as_slice()
    } else {
        lines
    };

    let del_hex = if env.dark { "#D14D41" } else { "#AF3029" };
    let add_hex = if env.dark { "#879A39" } else { "#66800B" };
    let (dr, dg, db) = parse_hex_u16(del_hex);
    let (ar, ag, ab) = parse_hex_u16(add_hex);

    let mut full = String::new();
    let attrs = pango::AttrList::new();
    for (idx, line) in effective.iter().enumerate() {
        if idx > 0 {
            full.push('\n');
        }
        let line_start = full.len();
        let (sign, sign_color) = match line.op {
            DiffOp::Del => ("- ", Some((dr, dg, db))),
            DiffOp::Add => ("+ ", Some((ar, ag, ab))),
            DiffOp::Same => ("  ", None),
        };
        full.push_str(sign);
        let sign_end = full.len();
        if let Some((r, g, b)) = sign_color {
            insert_pango_attr(
                &attrs,
                pango::AttrColor::new_foreground(r, g, b).into(),
                line_start,
                sign_end,
            );
            insert_pango_attr(
                &attrs,
                pango::AttrInt::new_weight(pango::Weight::Bold).into(),
                line_start,
                sign_end,
            );
        }
        push_colored_runs(&mut full, &attrs, &line.runs, env.dark);
        let line_end = full.len();
        if let Some((r, g, b)) = sign_color {
            insert_pango_attr(
                &attrs,
                pango::AttrColor::new_background(r, g, b).into(),
                line_start,
                line_end,
            );
            insert_pango_attr(
                &attrs,
                pango::AttrInt::new_background_alpha(0x2600).into(),
                line_start,
                line_end,
            );
        }
    }

    let lbl = gtk4::Label::builder()
        .label(&full)
        .xalign(0.0)
        .yalign(0.0)
        .selectable(true)
        .build();
    lbl.set_attributes(Some(&attrs));

    wrap_code_scroll(lang, lbl)
}

fn push_colored_runs(out: &mut String, attrs: &pango::AttrList, runs: &[Run], dark: bool) {
    for run in runs {
        let start = out.len();
        out.push_str(&run.text);
        let end = out.len();
        if end == start {
            continue;
        }
        let look = code_colors::look(widget_token_to_reformed(run.token));
        let (r, g, b) = parse_hex_u16(look.color(dark));
        insert_pango_attr(
            attrs,
            pango::AttrColor::new_foreground(r, g, b).into(),
            start,
            end,
        );
        if look.bold {
            insert_pango_attr(
                attrs,
                pango::AttrInt::new_weight(pango::Weight::Bold).into(),
                start,
                end,
            );
        }
        if look.italic {
            insert_pango_attr(
                attrs,
                pango::AttrInt::new_style(pango::Style::Italic).into(),
                start,
                end,
            );
        }
    }
}

fn wrap_code_scroll(lang: Option<&str>, code_lbl: gtk4::Label) -> gtk4::Widget {
    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .css_classes(["hc-card-code"])
        .hexpand(true)
        .build();
    if let Some(l) = lang.filter(|s| !s.is_empty() && *s != "text") {
        outer.append(
            &gtk4::Label::builder()
                .label(l.to_uppercase())
                .css_classes(["hc-card-section-title"])
                .xalign(0.0)
                .margin_top(0)
                .margin_bottom(2)
                .build(),
        );
    }
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Automatic)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .focusable(false)
        .child(&code_lbl)
        .build();
    outer.append(&scroll);
    outer.upcast()
}

fn build_progress(value: u32, max: u32, label: Option<&str>) -> gtk4::Widget {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .build();
    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();
    if let Some(text) = label.filter(|s| !s.is_empty()) {
        head.append(
            &gtk4::Label::builder()
                .label(text)
                .css_classes(["hc-card-item-sub"])
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
    }
    head.append(
        &gtk4::Label::builder()
            .label(format!("{value}/{max}"))
            .css_classes(["hc-card-item-meta"])
            .xalign(1.0)
            .build(),
    );
    col.append(&head);

    let bar = gtk4::ProgressBar::new();
    let frac = if max == 0 {
        0.0
    } else {
        (f64::from(value) / f64::from(max)).clamp(0.0, 1.0)
    };
    bar.set_fraction(frac);
    bar.set_hexpand(true);
    col.append(&bar);
    col.upcast()
}

fn build_image(env: &Rc<CardEnv>, url: &str, alt: &str, aspect: Aspect) -> gtk4::Widget {
    let (ratio, min_h) = match aspect {
        Aspect::Square => (1.0_f32, 200),
        Aspect::Wide => (16.0 / 9.0, 176),
        Aspect::Tall => (3.0 / 4.0, 260),
    };
    let frame = gtk4::AspectFrame::new(0.5, 0.5, ratio, false);
    frame.add_css_class("hc-card-item");
    frame.set_overflow(gtk4::Overflow::Hidden);
    frame.set_hexpand(true);
    frame.set_height_request(min_h);

    let fallback_text = if alt.trim().is_empty() { "Image" } else { alt };
    let placeholder = gtk4::Label::builder()
        .label(fallback_text)
        .css_classes(["hc-card-text-note"])
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .wrap(true)
        .build();
    frame.set_child(Some(&placeholder));

    if is_safe_image_url(url) {
        let frame_c = frame.clone();
        let alt_owned = alt.to_string();
        (env.callbacks.load_remote_picture)(
            url.to_string(),
            Box::new(move |tex| {
                if let Some(texture) = tex {
                    let pic = gtk4::Picture::new();
                    pic.set_content_fit(gtk4::ContentFit::Cover);
                    pic.set_can_shrink(true);
                    pic.set_hexpand(true);
                    pic.set_vexpand(true);
                    if !alt_owned.is_empty() {
                        pic.set_alternative_text(Some(&alt_owned));
                    }
                    pic.set_paintable(Some(&texture));
                    frame_c.set_child(Some(&pic));
                }
            }),
        );
    }

    frame.upcast()
}

fn build_count(env: &Rc<CardEnv>, of: &str, label: &str) -> gtk4::Widget {
    let (ticked, all) = env.state.borrow().count_prefix(&env.card, of);
    let badge = gtk4::Label::builder()
        .label(format!("{ticked}/{all} {label}"))
        .css_classes(["hc-card-badge"])
        .halign(gtk4::Align::Start)
        .build();

    let env_c = Rc::clone(env);
    let of_owned = of.to_string();
    let label_owned = label.to_string();
    let badge_c = badge.clone();
    env.register_count_updater(Box::new(move || {
        let (t, a) = env_c.state.borrow().count_prefix(&env_c.card, &of_owned);
        badge_c.set_label(&format!("{t}/{a} {label_owned}"));
    }));

    badge.upcast()
}

fn build_button(
    env: &Rc<CardEnv>,
    name: &str,
    label: &str,
    tone: Tone,
    icon: Option<crate::widget::tree::Icon>,
    action: Option<&Action>,
) -> gtk4::Widget {
    let btn = gtk4::Button::builder()
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .css_classes(["hc-pill-btn", "hc-card-button"])
        .build();
    match tone {
        Tone::Accent => btn.add_css_class("hc-primary-filled"),
        Tone::Bad => btn.add_css_class("hc-danger"),
        Tone::Good => btn.add_css_class("hc-success"),
        Tone::Warn => btn.add_css_class("hc-accent"),
        // Words alone are how a link looks in a card
        Tone::Neutral if matches!(action, Some(Action::Url { .. })) => btn.add_css_class("hc-link"),
        Tone::Neutral => {}
    }

    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .build();
    if let Some(ic) = icon
        && !icon_glyph(ic).is_empty()
    {
        content.append(&make_icon_label(ic, Tone::Neutral, 18.0));
    }
    content.append(&gtk4::Label::builder().label(label).build());
    btn.set_child(Some(&content));

    let enabled = action.is_some_and(|act| env.can_fire_action(act, true));
    btn.set_sensitive(enabled);

    if let Some(act) = action.cloned() {
        let env_c = Rc::clone(env);
        let name_owned = name.to_string();
        btn.connect_clicked(move |_| {
            env_c.fire_action(&name_owned, &act, true);
        });
    }

    btn.upcast()
}

fn build_toggle(
    env: &Rc<CardEnv>,
    name: &str,
    label: &str,
    checked: bool,
    action: Option<&Action>,
) -> gtk4::Widget {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .css_classes(["hc-card-item"])
        .valign(gtk4::Align::Center)
        .hexpand(true)
        .build();

    row.append(
        &gtk4::Label::builder()
            .label(label)
            .css_classes(["hc-card-item-title"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .hexpand(true)
            .build(),
    );

    let initial = match env.state.borrow().values.get(name) {
        Some(InputValue::Bool(v)) => *v,
        _ => checked,
    };
    let sw = gtk4::Switch::new();
    sw.set_active(initial);
    sw.set_state(initial);
    sw.set_valign(gtk4::Align::Center);
    let enabled = !env.inputs_locked() && action.is_none_or(|a| env.can_fire_action(a, false));
    sw.set_sensitive(enabled);

    let env_c = Rc::clone(env);
    let name_owned = name.to_string();
    let action_owned = action.cloned();
    sw.connect_state_set(move |_, state| {
        env_c
            .state
            .borrow_mut()
            .values
            .insert(name_owned.clone(), InputValue::Bool(state));
        env_c.refresh_counts();
        if let Some(act) = &action_owned {
            env_c.fire_action(&name_owned, act, false);
        } else {
            (env_c.callbacks.on_local_change)();
        }
        glib::Propagation::Proceed
    });

    row.append(&sw);
    row.upcast()
}

struct SliderSpec<'a> {
    name: &'a str,
    label: &'a str,
    min: i32,
    max: i32,
    step: u32,
    value: i32,
    unit: Option<&'a str>,
    action: Option<&'a Action>,
}

fn build_slider(env: &Rc<CardEnv>, spec: SliderSpec<'_>) -> gtk4::Widget {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .css_classes(["hc-card-item"])
        .hexpand(true)
        .build();

    let initial = match env.state.borrow().values.get(spec.name) {
        Some(InputValue::Int(v)) => snap_slider_value(spec.min, spec.max, spec.step, *v as f64),
        _ => snap_slider_value(spec.min, spec.max, spec.step, f64::from(spec.value)),
    };
    let unit_str = spec.unit.unwrap_or("");

    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();
    head.append(
        &gtk4::Label::builder()
            .label(spec.label)
            .css_classes(["hc-card-item-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let val_lbl = gtk4::Label::builder()
        .label(format!("{initial}{unit_str}"))
        .css_classes(["hc-card-item-meta"])
        .xalign(1.0)
        .build();
    head.append(&val_lbl);
    col.append(&head);

    let step_i = spec.step.max(1) as i32;
    let safe_max = spec.max.max(spec.min.saturating_add(step_i));
    let scale = gtk4::Scale::with_range(
        gtk4::Orientation::Horizontal,
        f64::from(spec.min),
        f64::from(safe_max),
        f64::from(step_i),
    );
    scale.set_draw_value(false);
    scale.set_round_digits(0);
    scale.set_value(f64::from(initial));
    scale.set_hexpand(true);

    let enabled = !env.inputs_locked() && spec.action.is_none_or(|a| env.can_fire_action(a, false));
    scale.set_sensitive(enabled);

    let last_val = Rc::new(Cell::new(initial));
    let debounce_gen = Rc::new(Cell::new(0u64));
    let env_c = Rc::clone(env);
    let name_owned = spec.name.to_string();
    let unit_owned = unit_str.to_string();
    let action_owned = spec.action.cloned();
    let min = spec.min;
    let max = spec.max;
    let step = spec.step;
    let lbl_c = val_lbl.clone();

    scale.connect_value_changed(move |s| {
        let snapped = snap_slider_value(min, max, step, s.value());
        lbl_c.set_label(&format!("{snapped}{unit_owned}"));
        if snapped == last_val.get() {
            return;
        }
        last_val.set(snapped);
        env_c
            .state
            .borrow_mut()
            .values
            .insert(name_owned.clone(), InputValue::Int(i64::from(snapped)));
        if let Some(act) = action_owned.clone() {
            let next_gen = debounce_gen.get().wrapping_add(1);
            debounce_gen.set(next_gen);
            let gen_c = Rc::clone(&debounce_gen);
            let env_t = Rc::clone(&env_c);
            let name_t = name_owned.clone();
            glib::timeout_add_local_once(Duration::from_millis(180), move || {
                if gen_c.get() == next_gen {
                    env_t.fire_action(&name_t, &act, false);
                }
            });
        } else {
            (env_c.callbacks.on_local_change)();
        }
    });

    col.append(&scale);
    col.upcast()
}

fn build_choice(
    env: &Rc<CardEnv>,
    name: &str,
    label: &str,
    value: Option<&str>,
    action: Option<&Action>,
    children: &[Node],
) -> gtk4::Widget {
    let opts: Vec<(String, String)> = children
        .iter()
        .filter_map(|c| match c {
            Node::Opt { value, label } => Some((value.clone(), label.clone())),
            _ => None,
        })
        .collect();

    let chosen = match env.state.borrow().values.get(name) {
        Some(InputValue::Text(s)) => Some(s.clone()),
        _ => value.map(ToString::to_string),
    };
    let enabled = !env.inputs_locked() && action.is_none_or(|a| env.can_fire_action(a, false));

    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .css_classes(["hc-card-item"])
        .hexpand(true)
        .build();
    col.append(
        &gtk4::Label::builder()
            .label(label)
            .css_classes(["hc-card-item-title"])
            .xalign(0.0)
            .build(),
    );

    // Side by side as long as their words have room, else a list to choose from
    let letters: usize = opts.iter().map(|(_, label)| label.chars().count()).sum();
    if opts.len() <= 4 && letters + 4 * opts.len() <= 40 {
        let group = gtk4::Box::builder()
            .spacing(2)
            .homogeneous(true)
            .css_classes(["hc-card-choice"])
            .build();
        let buttons: Rc<Vec<(String, gtk4::Button)>> = Rc::new(
            opts.iter()
                .map(|(ov, ol)| {
                    let b = gtk4::Button::with_label(ol);
                    b.add_css_class("hc-card-choice-btn");
                    if chosen.as_deref() == Some(ov.as_str()) {
                        b.add_css_class("hc-chosen");
                    }
                    b.set_sensitive(enabled);
                    group.append(&b);
                    (ov.clone(), b)
                })
                .collect(),
        );

        for (ov, btn) in buttons.iter() {
            let btns_c = Rc::clone(&buttons);
            let env_c = Rc::clone(env);
            let name_owned = name.to_string();
            let ov_owned = ov.clone();
            let action_owned = action.cloned();
            btn.connect_clicked(move |_| {
                for (val, sibling) in btns_c.iter() {
                    if *val == ov_owned {
                        sibling.add_css_class("hc-chosen");
                    } else {
                        sibling.remove_css_class("hc-chosen");
                    }
                }
                env_c
                    .state
                    .borrow_mut()
                    .values
                    .insert(name_owned.clone(), InputValue::Text(ov_owned.clone()));
                if let Some(act) = &action_owned {
                    env_c.fire_action(&name_owned, act, false);
                } else {
                    (env_c.callbacks.on_local_change)();
                }
            });
        }
        col.append(&group);
    } else {
        let labels: Vec<&str> = opts.iter().map(|(_, ol)| ol.as_str()).collect();
        let dd = gtk4::DropDown::from_strings(&labels);
        if let Some(sel_val) = chosen.as_deref()
            && let Some(idx) = opts.iter().position(|(ov, _)| ov == sel_val)
        {
            dd.set_selected(idx as u32);
        }
        dd.set_sensitive(enabled);
        dd.set_hexpand(true);

        let opts_vals: Rc<Vec<String>> = Rc::new(opts.into_iter().map(|(ov, _)| ov).collect());
        let env_c = Rc::clone(env);
        let name_owned = name.to_string();
        let action_owned = action.cloned();
        dd.connect_selected_notify(move |d| {
            let idx = d.selected() as usize;
            let Some(val) = opts_vals.get(idx) else {
                return;
            };
            env_c
                .state
                .borrow_mut()
                .values
                .insert(name_owned.clone(), InputValue::Text(val.clone()));
            if let Some(act) = &action_owned {
                env_c.fire_action(&name_owned, act, false);
            } else {
                (env_c.callbacks.on_local_change)();
            }
        });
        col.append(&dd);
    }

    col.upcast()
}

fn build_field(
    env: &Rc<CardEnv>,
    name: &str,
    label: &str,
    value: Option<&str>,
    action: Option<&Action>,
) -> gtk4::Widget {
    let col = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(10)
        .css_classes(["hc-card-item"])
        .hexpand(true)
        .build();
    col.append(
        &gtk4::Label::builder()
            .label(label)
            .css_classes(["hc-card-item-sub"])
            .xalign(0.0)
            .build(),
    );

    let initial = match env.state.borrow().values.get(name) {
        Some(InputValue::Text(s)) => s.clone(),
        _ => value.unwrap_or("").to_string(),
    };
    let enabled = !env.inputs_locked() && action.is_none_or(|a| env.can_fire_action(a, false));

    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();

    let entry = gtk4::Entry::new();
    entry.set_text(&initial);
    entry.set_placeholder_text(Some(label));
    entry.set_hexpand(true);
    entry.set_sensitive(enabled);

    {
        let env_c = Rc::clone(env);
        let name_owned = name.to_string();
        let has_action = action.is_some();
        entry.connect_changed(move |e| {
            env_c
                .state
                .borrow_mut()
                .values
                .insert(name_owned.clone(), InputValue::Text(e.text().to_string()));
            if !has_action {
                (env_c.callbacks.on_local_change)();
            }
        });
    }

    row.append(&entry);

    if let Some(act) = action.cloned() {
        let submit = gtk4::Button::with_label(&crate::copy::shared().card.send);
        submit.add_css_class("hc-pill-btn");
        submit.add_css_class("hc-primary-filled");
        submit.set_sensitive(enabled);

        let fire_submit = {
            let env_c = Rc::clone(env);
            let name_owned = name.to_string();
            let entry_c = entry.clone();
            let act_c = act.clone();
            Rc::new(move || {
                env_c.state.borrow_mut().values.insert(
                    name_owned.clone(),
                    InputValue::Text(entry_c.text().to_string()),
                );
                env_c.fire_action(&name_owned, &act_c, false);
            })
        };

        {
            let f = Rc::clone(&fire_submit);
            submit.connect_clicked(move |_| f());
        }
        {
            let f = Rc::clone(&fire_submit);
            entry.connect_activate(move |_| f());
        }
        row.append(&submit);
    }

    col.append(&row);
    col.upcast()
}

fn build_stepper(
    env: &Rc<CardEnv>,
    name: &str,
    label: &str,
    value: i32,
    min: i32,
    max: i32,
    texts: &[String],
) -> gtk4::Widget {
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .css_classes(["hc-card-item"])
        .valign(gtk4::Align::Center)
        .hexpand(true)
        .build();

    row.append(
        &gtk4::Label::builder()
            .label(label)
            .css_classes(["hc-card-item-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    row.append(&build_stepper_buttons(env, name, value, min, max, texts));
    row.upcast()
}

fn build_stepper_buttons(
    env: &Rc<CardEnv>,
    name: &str,
    value: i32,
    min: i32,
    max: i32,
    texts: &[String],
) -> gtk4::Widget {
    let clamped_max = max.max(min);
    let initial = match env.state.borrow().values.get(name) {
        Some(InputValue::Int(v)) => (*v as i32).clamp(min, clamped_max),
        _ => value.clamp(min, clamped_max),
    };
    let current = Rc::new(Cell::new(initial));
    let enabled = !env.inputs_locked();

    let pill = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(2)
        .css_classes(["hc-card-stepper"])
        .valign(gtk4::Align::Center)
        .build();

    let minus_btn = gtk4::Button::with_label("−");
    minus_btn.add_css_class("hc-card-stepper-btn");
    minus_btn.set_sensitive(enabled && initial > min);

    let text_for = |val: i32, texts: &[String]| -> String {
        let idx = (val - min).max(0) as usize;
        texts.get(idx).cloned().unwrap_or_else(|| val.to_string())
    };
    let val_lbl = gtk4::Label::builder()
        .label(text_for(initial, texts))
        .css_classes(["hc-card-stepper-value"])
        .build();

    let plus_btn = gtk4::Button::with_label("+");
    plus_btn.add_css_class("hc-card-stepper-btn");
    plus_btn.set_sensitive(enabled && initial < clamped_max);

    let texts_owned: Rc<Vec<String>> = Rc::new(texts.to_vec());
    let apply_step = {
        let env_c = Rc::clone(env);
        let cur_c = Rc::clone(&current);
        let lbl_c = val_lbl.clone();
        let minus_c = minus_btn.clone();
        let plus_c = plus_btn.clone();
        let texts_c = Rc::clone(&texts_owned);
        let name_owned = name.to_string();
        Rc::new(move |delta: i32| {
            let next = (cur_c.get() + delta).clamp(min, clamped_max);
            if next == cur_c.get() {
                return;
            }
            cur_c.set(next);
            let idx = (next - min).max(0) as usize;
            let shown = texts_c
                .get(idx)
                .cloned()
                .unwrap_or_else(|| next.to_string());
            lbl_c.set_label(&shown);
            minus_c.set_sensitive(enabled && next > min);
            plus_c.set_sensitive(enabled && next < clamped_max);
            env_c
                .state
                .borrow_mut()
                .values
                .insert(name_owned.clone(), InputValue::Int(i64::from(next)));
            env_c.refresh_portions();
            (env_c.callbacks.on_local_change)();
        })
    };

    {
        let step_fn = Rc::clone(&apply_step);
        minus_btn.connect_clicked(move |_| step_fn(-1));
    }
    {
        let step_fn = Rc::clone(&apply_step);
        plus_btn.connect_clicked(move |_| step_fn(1));
    }

    pill.append(&minus_btn);
    pill.append(&val_lbl);
    pill.append(&plus_btn);
    pill.upcast()
}

fn build_people(groups: &[PeopleGroup]) -> gtk4::Widget {
    let outer = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(12)
        .hexpand(true)
        .build();

    for group in groups {
        let gbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .build();
        gbox.append(
            &gtk4::Label::builder()
                .label(&group.label)
                .css_classes(["hc-card-section-title"])
                .xalign(0.0)
                .margin_top(2)
                .margin_bottom(2)
                .build(),
        );

        let flow = gtk4::FlowBox::new();
        flow.set_selection_mode(gtk4::SelectionMode::None);
        flow.set_column_spacing(14);
        flow.set_row_spacing(8);
        flow.set_activate_on_single_click(false);

        for person in &group.people {
            let p_row = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(8)
                .valign(gtk4::Align::Center)
                .build();

            let avatar = gtk4::Label::builder()
                .label(&person.initials)
                .css_classes(["hc-card-avatar"])
                .halign(gtk4::Align::Center)
                .valign(gtk4::Align::Center)
                .build();
            match group.answer {
                Answer::Yes => avatar.add_css_class("hc-ans-yes"),
                Answer::No => avatar.add_css_class("hc-ans-no"),
                Answer::Maybe => avatar.add_css_class("hc-ans-maybe"),
                Answer::Open => {}
            }
            p_row.append(&avatar);

            let info = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(1)
                .build();
            let name_lbl = gtk4::Label::builder()
                .label(&person.name)
                .css_classes([if group.answer == Answer::No {
                    "hc-card-item-sub"
                } else {
                    "hc-card-item-title"
                }])
                .xalign(0.0)
                .build();
            info.append(&name_lbl);
            if let Some(note) = person.note.as_deref().filter(|s| !s.is_empty()) {
                info.append(
                    &gtk4::Label::builder()
                        .label(note)
                        .css_classes(["hc-card-item-sub"])
                        .xalign(0.0)
                        .build(),
                );
            }
            p_row.append(&info);

            flow.insert(&p_row, -1);
            if let Some(fbc) = p_row.parent().and_downcast::<gtk4::FlowBoxChild>() {
                fbc.set_focusable(false);
            }
        }

        if let Some(more) = group.more.as_deref().filter(|s| !s.is_empty()) {
            let more_lbl = gtk4::Label::builder()
                .label(more)
                .css_classes(["hc-card-text-note"])
                .valign(gtk4::Align::Center)
                .build();
            flow.insert(&more_lbl, -1);
            if let Some(fbc) = more_lbl.parent().and_downcast::<gtk4::FlowBoxChild>() {
                fbc.set_focusable(false);
            }
        }

        gbox.append(&flow);
        outer.append(&gbox);
    }

    outer.upcast()
}

fn build_pages(env: &Rc<CardEnv>, current: u32, pages: &[Page]) -> gtk4::Widget {
    let stack = gtk4::Stack::new();
    stack.set_vhomogeneous(false);
    stack.set_hhomogeneous(false);
    stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
    stack.set_transition_duration(motion::sped_up(140));
    stack.set_hexpand(true);

    for (idx, page) in pages.iter().enumerate() {
        let pbox = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .hexpand(true)
            .build();
        append_nodes(env, &pbox, &page.children);
        stack.add_named(&pbox, Some(&format!("page-{idx}")));
    }

    if !pages.is_empty() {
        let active = env
            .state
            .borrow()
            .selected_hours_row
            .filter(|&r| r < pages.len())
            .unwrap_or((current as usize).min(pages.len().saturating_sub(1)));
        stack.set_visible_child_name(&format!("page-{active}"));
    }

    env.register_pages_stack(current, pages.len(), stack.clone());
    stack.upcast()
}
