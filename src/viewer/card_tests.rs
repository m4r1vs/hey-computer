//! Pure-Rust, display-free tests for native GTK4 widget cards, fixture decoding,
//! static HTML sanitization, icon/scene/sky coverage, and interactive state logic.

use std::collections::HashSet;
use std::path::Path;

use gtk4::cairo;
use hey_computer::protocol::WidgetSpec;
use hey_computer::viewer_core::loader::ViewerTurn;
use hey_computer::widget::static_html::render_card_static_html;
use hey_computer::widget::tree::{
    Card, CardState, Icon, InputValue, Node, Portion, Scene, Sky, Stop, StopState, Tone, Track,
    TrackState,
};
use hey_computer::widget::{Ctx, count_texts, expand, initial_values};
use serde_json::Value;

use super::cards::charts::{draw_sky_icon, draw_track_rail};
use super::cards::{
    ChartPalette, format_degrees, icon_glyph, is_safe_image_url, is_safe_url, scene_filename,
    snap_slider_value, widget_token_to_reformed,
};
use super::state::{CardRuntimeState, superseded_card_keys};

fn load_fixture_paths(group: &str) -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/widgets")
        .join(group);
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", dir.display()))
        .map(|entry| entry.expect("dir entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    paths.sort();
    paths
}

#[test]
fn all_widget_fixtures_decode_seed_state_and_render_safe_static_html() {
    let mut total = 0usize;
    for group in ["expand", "authored", "tolerant"] {
        for path in load_fixture_paths(group) {
            total += 1;
            let raw = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            let fixture: Value = serde_json::from_str(&raw)
                .unwrap_or_else(|e| panic!("json {}: {e}", path.display()));

            // Decode the wire `view` card directly (including tolerant fixtures).
            let card: Card = serde_json::from_value(fixture["view"].clone())
                .unwrap_or_else(|e| panic!("decode view {}: {e}", path.display()));

            // For expand/authored fixtures that include `input`, also verify `widget::expand`.
            if let Some(input) = fixture.get("input").and_then(Value::as_object)
                && let Some(kind) = input.get("kind").and_then(Value::as_str)
            {
                let title = input.get("title").and_then(Value::as_str).unwrap_or("");
                let data = input.get("data").unwrap_or(&Value::Null);
                let state = match input.get("state").and_then(Value::as_str) {
                    Some("done") => CardState::Done,
                    _ => CardState::Active,
                };
                let automated = input
                    .get("automated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let enacts_plan = input
                    .get("enacts_plan")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let expanded = expand(
                    kind,
                    title,
                    data,
                    Ctx {
                        state,
                        automated,
                        enacts_plan,
                    },
                );
                assert_eq!(
                    expanded.card.state,
                    card.state,
                    "state mismatch for {}",
                    path.display()
                );
            }

            // Seed CardRuntimeState cleanly and check count_prefix matches widget::values.
            let mut runtime = CardRuntimeState::default();
            runtime.seed_from_card(&card);

            let ref_initial = initial_values(&card);
            for (k, v) in &ref_initial {
                // Fields with None default to "" in initial_values, whereas runtime only seeds
                // explicit `Some(v)` — verify any key seeded in runtime matches ref_initial.
                if let Some(seeded) = runtime.values.get(k) {
                    assert_eq!(
                        seeded,
                        v,
                        "seeded value mismatch for {k} in {}",
                        path.display()
                    );
                }
            }

            let expected_counts = count_texts(&card, &ref_initial);
            let mut actual_counts = Vec::new();
            card.walk(&mut |node| {
                if let Node::Count { of, label } = node {
                    let (t, a) = runtime.count_prefix(&card, of);
                    actual_counts.push(format!("{t}/{a} {label}"));
                }
            });
            assert_eq!(
                actual_counts,
                expected_counts,
                "count_prefix mismatch for {}",
                path.display()
            );

            // Render static HTML and assert zero script or javascript: leaks.
            let html = render_card_static_html(&card);
            let lower = html.to_ascii_lowercase();
            assert!(
                !lower.contains("<script"),
                "raw <script leak in {}: {html}",
                path.display()
            );
            assert!(
                !lower.contains("javascript:"),
                "javascript: URI leak in {}: {html}",
                path.display()
            );
        }
    }
    assert!(total > 20, "expected > 20 fixtures, checked {total}");
}

#[test]
fn icon_glyph_covers_every_icon_variant_with_non_empty_glyphs() {
    assert_eq!(Icon::ALL.len(), 28);
    for &icon in Icon::ALL {
        let glyph = icon_glyph(icon);
        assert!(!glyph.is_empty(), "empty glyph for {icon:?}");
        let raw_name = format!("{icon:?}");
        assert_ne!(glyph, raw_name, "raw enum name leaked for {icon:?}");
        assert!(
            !glyph.eq_ignore_ascii_case(&raw_name),
            "raw enum name leaked for {icon:?}"
        );
    }
    assert_eq!(icon_glyph(Icon::None), "");
}

#[test]
fn scene_filename_covers_every_scene_and_asset_file_exists() {
    assert_eq!(Scene::ALL.len(), 16);
    let scenes_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/scenes");
    let mut seen = HashSet::new();
    for &scene in Scene::ALL {
        let filename =
            scene_filename(scene).unwrap_or_else(|| panic!("missing scene_filename for {scene:?}"));
        assert!(
            filename.ends_with(".webp"),
            "unexpected scene extension for {scene:?}: {filename}"
        );
        assert!(
            seen.insert(filename),
            "duplicate scene filename {filename} for {scene:?}"
        );
        let full = scenes_dir.join(filename);
        assert!(
            full.is_file(),
            "scene asset missing on disk: {}",
            full.display()
        );
    }
    assert_eq!(scene_filename(Scene::None), None);
}

#[test]
fn sky_all_has_13_distinct_variants_and_draws_in_headless_cairo() {
    assert_eq!(Sky::ALL.len(), 13);
    let unique: HashSet<_> = Sky::ALL
        .iter()
        .map(|s| serde_json::to_string(s).unwrap())
        .collect();
    assert_eq!(unique.len(), 13);

    for &sky in Sky::ALL {
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::ARgb32, 64, 64).expect("cairo surface");
        {
            let cr = cairo::Context::new(&surface).expect("cairo context");
            draw_sky_icon(&cr, sky, 0.0, 0.0, 64.0, false);
        }
        surface.flush();
        let data = surface.data().expect("surface bytes");
        assert!(
            data.iter().any(|&b| b != 0),
            "Sky::{sky:?} produced blank canvas"
        );
    }

    // Sky::None must remain completely transparent.
    let mut empty =
        cairo::ImageSurface::create(cairo::Format::ARgb32, 32, 32).expect("cairo surface");
    {
        let cr = cairo::Context::new(&empty).expect("cairo context");
        draw_sky_icon(&cr, Sky::None, 0.0, 0.0, 32.0, true);
    }
    empty.flush();
    let empty_bytes = empty.data().expect("empty bytes");
    assert!(empty_bytes.iter().all(|&b| b == 0));
}

/// cairo joins an arc to the point where the text before it ended.
#[test]
fn no_line_runs_from_the_labels_of_a_track_to_its_stops() {
    let stop = |label: &str, value: &str, state| Stop {
        label: label.to_string(),
        value: Some(value.to_string()),
        state,
    };
    let track = Track {
        into: Some("main".to_string()),
        state: TrackState::Open,
        draft: false,
        stops: vec![
            stop("HAR-240", "In Review", StopState::Plain),
            stop("Pipeline", "passed", StopState::Done),
            stop("Approvals", "1 of 2", StopState::Now),
            stop("Threads", "2 open", StopState::Open),
        ],
    };
    let mut surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, 680, 114).expect("cairo surface");
    {
        let cr = cairo::Context::new(&surface).expect("cairo context");
        draw_track_rail(&cr, 680.0, &ChartPalette::resolve(false), &track);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().expect("surface bytes");
    let drawn = |xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
        ys.into_iter()
            .any(|y| xs.clone().any(|x| data[y * stride + x * 4 + 3] != 0))
    };
    assert!(drawn(630..658, 14..38), "the end of the track is missing");
    assert!(
        !drawn(480..560, 76..100),
        "a line crosses the space between the labels of two stops"
    );
    assert!(
        !drawn(598..606, 62..70),
        "the ring of an open stop is not empty"
    );
}

#[test]
fn card_group_superseding_locks_older_cards_only() {
    let make_widget = |id: &str, group: Option<&str>| {
        let card = Card {
            title: format!("Card {id}"),
            subtitle: None,
            group: group.map(ToString::to_string),
            state: CardState::Active,
            children: vec![],
        };
        WidgetSpec {
            id: id.into(),
            slot: None,
            kind: "day_plan".into(),
            title: card.title.clone(),
            data: Value::Null,
            view: Some(serde_json::to_value(&card).unwrap()),
            rev: None,
        }
    };
    let make_turn = |turn_id: &str, widgets: Vec<WidgetSpec>| ViewerTurn {
        id: turn_id.into(),
        turn_id: Some(1),
        conversation_id: Some(1),
        prompt: String::new(),
        hide_prompt: false,
        badge: String::new(),
        profile: "default".into(),
        lane: "human".into(),
        origin: "human".into(),
        status: "completed".into(),
        error_message: None,
        fail_reason: None,
        suppressed_token: None,
        schedule_id: None,
        schedule_name: None,
        project_slug: None,
        created_at: String::new(),
        duration_ms: None,
        reading_time: String::new(),
        word_count: 0,
        denied: Vec::new(),
        widgets,
        status_notes: Vec::new(),
        pending_question: None,
        tool_icons: Vec::new(),
        markdown: String::new(),
        html: String::new(),
        segments: None,
        is_morning_brief: false,
        drop_cap_hint: false,
        hidden: false,
    };

    let turns = vec![
        make_turn(
            "t1",
            vec![
                make_widget("w1", Some("day_plan:2026-12-30")),
                make_widget("w_ungrouped", None),
            ],
        ),
        make_turn(
            "t2",
            vec![
                make_widget("w2", Some("day_plan:2026-12-30")),
                make_widget("w_other", Some("hue")),
            ],
        ),
    ];

    let superseded = superseded_card_keys(&turns);
    assert!(superseded.contains(&("t1".into(), "w1".into())));
    assert!(!superseded.contains(&("t2".into(), "w2".into())));
    assert!(!superseded.contains(&("t1".into(), "w_ungrouped".into())));
    assert!(!superseded.contains(&("t2".into(), "w_other".into())));
}

#[test]
fn portion_stepper_and_count_edge_cases() {
    let card = Card {
        title: "Pancakes".into(),
        subtitle: None,
        group: None,
        state: CardState::Active,
        children: vec![
            Node::Stepper {
                name: "portions".into(),
                label: "Servings".into(),
                value: 2,
                min: 2,
                max: 4,
                texts: vec!["2".into(), "3".into(), "4".into()],
                children: vec![],
            },
            Node::Count {
                of: "ing".into(),
                label: "ready".into(),
            },
            Node::Item {
                title: "Milk".into(),
                subtitle: None,
                meta: Some("200 ml".into()),
                icon: None,
                tone: Tone::Neutral,
                url: None,
                name: Some("ing.0".into()),
                checked: Some(false),
                portion: Some(Portion {
                    of: Some("portions".into()),
                    amounts: vec!["200".into(), "300".into(), "400".into()],
                    units: vec!["ml".into(), "ml".into(), "ml".into()],
                }),
                action: None,
                children: vec![],
            },
            Node::Item {
                title: "Pinch of salt".into(),
                subtitle: None,
                meta: None,
                icon: None,
                tone: Tone::Neutral,
                url: None,
                name: Some("ing.1".into()),
                checked: Some(true),
                portion: Some(Portion {
                    of: None,
                    amounts: vec!["1".into()],
                    units: vec![],
                }),
                action: None,
                children: vec![],
            },
            Node::Toggle {
                name: "ing.2".into(),
                label: "Butter in pan".into(),
                checked: false,
                action: None,
            },
            Node::Toggle {
                name: "other.0".into(),
                label: "Unrelated".into(),
                checked: true,
                action: None,
            },
        ],
    };

    let mut st = CardRuntimeState::default();
    st.seed_from_card(&card);

    // Initial counts: only `ing.*` counted (1 of 3 ticked), ignoring `other.0`.
    assert_eq!(st.count_prefix(&card, "ing"), (1, 3));
    assert_eq!(st.count_prefix(&card, "missing"), (0, 0));

    // Portion without `of` uses entry 0 with no unit suffix.
    if let Node::Item {
        portion: Some(p), ..
    } = &card.children[3]
    {
        assert_eq!(st.format_portion(&card, p).as_deref(), Some("1"));
    }

    // Out-of-bounds stepper below min clamps to index 0; above max falls back to first.
    st.values.insert("portions".into(), InputValue::Int(0));
    if let Node::Item {
        portion: Some(p), ..
    } = &card.children[2]
    {
        assert_eq!(st.format_portion(&card, p).as_deref(), Some("200 ml"));
    }
    st.values.insert("portions".into(), InputValue::Int(4));
    if let Node::Item {
        portion: Some(p), ..
    } = &card.children[2]
    {
        assert_eq!(st.format_portion(&card, p).as_deref(), Some("400 ml"));
    }

    // Toggling items and toggles updates prefix count immediately.
    st.values.insert("ing.0".into(), InputValue::Bool(true));
    st.values.insert("ing.2".into(), InputValue::Bool(true));
    assert_eq!(st.count_prefix(&card, "ing"), (3, 3));
}

#[test]
fn url_sanitization_slider_snapping_degrees_and_tokens() {
    assert!(is_safe_url("https://example.org/path"));
    assert!(is_safe_url("http://example.org"));
    assert!(is_safe_url("mailto:test@example.org"));
    assert!(!is_safe_url("javascript:alert(1)"));
    assert!(!is_safe_url("file:///etc/passwd"));
    assert!(!is_safe_url("https://example.org/\nfoo"));

    assert!(is_safe_image_url("https://img.example.org/a.png"));
    assert!(!is_safe_image_url("mailto:a@b.com"));
    assert!(!is_safe_image_url("data:image/png;base64,AAAA"));

    assert_eq!(snap_slider_value(0, 100, 10, 44.0), 40);
    assert_eq!(snap_slider_value(0, 100, 10, 46.0), 50);
    assert_eq!(snap_slider_value(0, 100, 10, -20.0), 0);
    assert_eq!(snap_slider_value(0, 100, 10, 150.0), 100);
    assert_eq!(snap_slider_value(10, 10, 5, 12.0), 10);

    assert_eq!(format_degrees(-4), "−4°");
    assert_eq!(format_degrees(21), "21°");

    // Every widget Token maps cleanly to markdown_reformed::colors::look.
    for tok in [
        hey_computer::widget::tree::Token::Fg,
        hey_computer::widget::tree::Token::Comment,
        hey_computer::widget::tree::Token::Kw,
        hey_computer::widget::tree::Token::Decl,
        hey_computer::widget::tree::Token::Num,
        hey_computer::widget::tree::Token::Op,
        hey_computer::widget::tree::Token::Type,
        hey_computer::widget::tree::Token::Prim,
        hey_computer::widget::tree::Token::Str,
        hey_computer::widget::tree::Token::Fn,
        hey_computer::widget::tree::Token::Const,
        hey_computer::widget::tree::Token::Meta,
        hey_computer::widget::tree::Token::Module,
        hey_computer::widget::tree::Token::Del,
        hey_computer::widget::tree::Token::Title,
        hey_computer::widget::tree::Token::Strong,
        hey_computer::widget::tree::Token::Em,
    ] {
        let look = markdown_reformed::colors::look(widget_token_to_reformed(tok));
        assert!(look.light.starts_with('#'));
        assert!(look.dark.starts_with('#'));
    }
}
