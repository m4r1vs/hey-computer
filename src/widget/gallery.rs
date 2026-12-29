//! `hey-computer debug widget-gallery`: one page with every card fixture, drawn
//! by the script and the stylesheet that the app uses, so that a person (or an
//! agent, from a picture) can judge the look.
//!
//! Everything is read from a checkout when the command runs, so a change to
//! the stylesheet shows without a build. The page itself needs nothing: no
//! file, no network. The scenes of a cover are in it, and any other image is a
//! drawn placeholder.
//!
//! Each combination of colors, theme and width is a frame of its own, because
//! the theme hangs on a document's root and the width decides the layout.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::{Map, Value, json};

use super::tree::Scene;
use crate::viewer_core::{escape_json_for_inline_script, palette, palette_style};

/// The theme color of a wallpaper, by the names that `--palette` takes. `default`
/// is the stylesheet's own.
const PALETTES: [(&str, Option<&str>); 3] = [
    ("default", None),
    ("strong", Some("#c2185b")),
    ("grey", Some("#6f7174")),
];

#[derive(Debug, Clone)]
pub struct Gallery {
    /// The checkout.
    pub root: PathBuf,
    /// Only cards whose name (`expand/hue_rooms`) has one of these in it, or
    /// whose kind it is. Empty: every card.
    pub only: Vec<String>,
    /// Names, or colors as `#rrggbb`. Empty: every name.
    pub palettes: Vec<String>,
    /// `light`, `dark`. Empty: both.
    pub themes: Vec<String>,
    /// In CSS pixels. Empty: 720 and 340.
    pub widths: Vec<u32>,
    /// In glass mode, over a wallpaper from black to white.
    pub glass: bool,
}

impl Gallery {
    pub fn page(&self) -> Result<String> {
        let read = |path: &str| {
            let path = self.root.join(path);
            std::fs::read_to_string(&path)
                .with_context(|| format!("{} (is --root a checkout?)", path.display()))
        };
        let mut cards = fixture_cards(&self.root)?;
        cards.extend(made_cards(&cards));
        if !self.only.is_empty() {
            cards.retain(|card| {
                self.only.iter().any(|only| {
                    card["kind"] == only.as_str()
                        || card["name"]
                            .as_str()
                            .is_some_and(|name| name.contains(only.as_str()))
                })
            });
        }
        if cards.is_empty() {
            bail!("no card matches {}", self.only.join(", "));
        }

        let names: Vec<String> = PALETTES.iter().map(|(name, _)| name.to_string()).collect();
        let both = ["light".to_string(), "dark".to_string()];
        let mut frames = Vec::new();
        for name in or_all(&self.palettes, &names) {
            let style = colors(name)?;
            for width in or_all(&self.widths, &[720, 340]) {
                for theme in or_all(&self.themes, &both) {
                    if !both.contains(theme) {
                        bail!("`{theme}` is no theme: light or dark");
                    }
                    frames.push(json!({
                        "palette": name, "theme": theme, "width": width, "style": style,
                        "glass": self.glass,
                    }));
                }
            }
        }

        let data = json!({
            "css": read("assets/viewer.css")?,
            "script": read("assets/widgets.js")?,
            "copy": read("assets/copy.json")?,
            "scenes": scenes(&self.root, &cards)?,
            "cards": cards,
            "frames": frames,
        });
        Ok(PAGE.replace(
            "GALLERY_DATA",
            &escape_json_for_inline_script(&data.to_string()),
        ))
    }
}

fn or_all<'a, T>(chosen: &'a [T], all: &'a [T]) -> &'a [T] {
    if chosen.is_empty() { all } else { chosen }
}

/// The style of the root element, as the app's page has it.
fn colors(name: &str) -> Result<String> {
    let color = match PALETTES.iter().find(|(known, _)| *known == name) {
        Some((_, None)) => return Ok(String::new()),
        Some((_, Some(color))) => *color,
        None => name,
    };
    let raw = json!({ "primary_hex": color });
    let parsed = palette::parse_palette_json(&raw.to_string())
        .with_context(|| format!("`{name}` is no palette: default, strong, grey or #rrggbb"))?;
    Ok(palette_style(&parsed))
}

/// The pictures that `cards` name, as the addresses of images.
fn scenes(root: &Path, cards: &[Value]) -> Result<Map<String, Value>> {
    let shown = Value::from(cards).to_string();
    let mut scenes = Map::new();
    for scene in Scene::ALL {
        let name = serde_json::to_value(scene)?;
        let name = name.as_str().context("a scene has a name")?;
        if !shown.contains(&format!(r#""scene":"{name}""#)) {
            continue;
        }
        let path = root.join("assets/scenes").join(format!("{name}.webp"));
        // One that is not made yet is a head without a picture, as in the apps.
        let Ok(picture) = std::fs::read(&path) else {
            continue;
        };
        let picture = base64::engine::general_purpose::STANDARD.encode(picture);
        scenes.insert(
            name.to_string(),
            format!("data:image/webp;base64,{picture}").into(),
        );
    }
    Ok(scenes)
}

/// Every fixture that has a tree.
fn fixture_cards(root: &Path) -> Result<Vec<Value>> {
    let mut cards = Vec::new();
    for group in ["expand", "authored", "tolerant"] {
        let dir = root.join("tests/fixtures/widgets").join(group);
        let mut paths = std::fs::read_dir(&dir)
            .with_context(|| format!("{} (is --root a checkout?)", dir.display()))?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
        paths.sort();
        for path in paths {
            let fixture: Value = std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|text| Ok(serde_json::from_str(&text)?))
                .with_context(|| path.display().to_string())?;
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            cards.push(json!({
                "name": format!("{group}/{stem}"),
                "kind": fixture["input"]["kind"],
                "about": fixture["about"],
                "view": fixture["view"],
            }));
        }
    }
    Ok(cards)
}

/// What no fixture is: a replaced card, and cards that try to break the layout.
fn made_cards(fixtures: &[Value]) -> Vec<Value> {
    let view = |name: &str| {
        fixtures
            .iter()
            .find(|card| card["name"] == name)
            .map_or(Value::Null, |card| card["view"].clone())
    };
    let long = "Donaudampfschifffahrtselektrizitätenhauptbetriebswerkbauunterbeamtengesellschaft";
    let sentence =
        "This label goes on for much longer than any label should, and says so. ".repeat(4);
    let options = |count: usize| -> Vec<Value> {
        (0..count)
            .map(|i| json!({ "type": "option", "value": i.to_string(), "label": format!("Option {i}") }))
            .collect()
    };
    let items: Vec<Value> = (0..990)
        .map(|i| {
            json!({
                "type": "item", "title": format!("Task {i}"), "name": format!("task.{i}"),
                "checked": i % 3 == 0, "meta": format!("{i} min"),
            })
        })
        .collect();
    vec![
        json!({
            "name": "made/superseded",
            "about": "A newer card of the same group exists: only the links still work.",
            "superseded": true,
            "view": view("authored/every_element"),
        }),
        json!({
            "name": "made/long_words",
            "about": "Words and labels that do not fit.",
            "view": {
                "title": format!("{long} {long}"), "subtitle": sentence, "state": "active",
                "children": [
                    { "type": "item", "title": long, "subtitle": long, "meta": long, "icon": "train",
                      "name": "a.0", "checked": true, "tone": "bad",
                      "children": [{ "type": "badge", "text": long, "tone": "warn", "icon": "clock" }] },
                    { "type": "row", "children": [
                        { "type": "button", "name": "b", "label": sentence, "tone": "accent",
                          "action": { "type": "prompt", "text": "x" } },
                        { "type": "button", "name": "c", "label": long,
                          "action": { "type": "url", "url": "https://example.org" } },
                    ] },
                    { "type": "toggle", "name": "d", "label": sentence, "checked": false },
                    { "type": "slider", "name": "e", "label": sentence, "unit": long,
                      "min": -5, "max": 5, "step": 1, "value": 0 },
                    { "type": "choice", "name": "f", "label": long, "value": "l", "children": [
                        { "type": "option", "value": "l", "label": sentence },
                        { "type": "option", "value": "s", "label": "Short" },
                    ] },
                    { "type": "field", "name": "g", "label": sentence, "value": long },
                    { "type": "progress", "value": 9, "max": 4, "label": long },
                    { "type": "code", "lines": [[{ "token": "str", "text": long.repeat(4) }]] },
                ],
            },
        }),
        json!({
            "name": "made/right_to_left",
            "about": "Arabic and Hebrew, with Latin words between them. Invented text.",
            "view": {
                "title": "رحلة إلى برلين", "subtitle": "من 14 إلى 16 مارس", "state": "active",
                "children": [
                    { "type": "list", "children": [
                        { "type": "item", "title": "شراء تذكرة ICE 1042", "meta": "09:12", "icon": "train",
                          "name": "a.0", "checked": true },
                        { "type": "item", "title": "הזמנת מלון ליד התחנה", "subtitle": "צ׳ק אין מ־15:00",
                          "name": "a.1", "checked": false },
                    ] },
                    { "type": "count", "of": "a", "label": "جاهز" },
                    { "type": "slider", "name": "s", "label": "المدة", "unit": "min",
                      "min": 0, "max": 60, "step": 5, "value": 20 },
                    { "type": "toggle", "name": "t", "label": "تذكير", "checked": true },
                    { "type": "progress", "value": 1, "max": 3, "label": "الحقيبة" },
                    { "type": "disclosure", "title": "التفاصيل", "children": [] },
                    { "type": "field", "name": "f", "label": "ملاحظة", "value": "",
                      "action": { "type": "compose", "text": "x" } },
                ],
            },
        }),
        json!({
            "name": "made/many_options",
            "about": "200 options, where a daemon sends at most 12.",
            "view": { "title": "Too many options", "state": "active", "children": [
                { "type": "choice", "name": "few", "label": "Five", "value": "1", "children": options(5) },
                { "type": "choice", "name": "many", "label": "Two hundred", "value": "3",
                  "children": options(200) },
            ] },
        }),
        json!({
            "name": "made/many_nodes",
            "about": "1,000 elements, the most a built-in card has.",
            "view": { "title": "A thousand elements", "state": "active", "children": [
                { "type": "count", "of": "task", "label": "done" },
                { "type": "disclosure", "title": "990 tasks",
                  "children": [{ "type": "list", "children": items }] },
            ] },
        }),
    ]
}

const PAGE: &str = include_str!("gallery.html");

#[cfg(test)]
mod tests {
    use super::*;

    fn gallery(only: &[&str]) -> Gallery {
        Gallery {
            root: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            only: only.iter().map(|only| only.to_string()).collect(),
            palettes: Vec::new(),
            themes: Vec::new(),
            widths: Vec::new(),
            glass: false,
        }
    }

    fn data(page: &str) -> Value {
        let (_, rest) = page
            .split_once(r#"id="gallery-data">"#)
            .expect("the data block");
        let (data, _) = rest.split_once("</script>").expect("its end");
        serde_json::from_str(data).expect("JSON")
    }

    #[test]
    fn the_page_shows_every_fixture_in_every_look() {
        let data = data(&gallery(&[]).page().unwrap());
        let names: Vec<&str> = data["cards"]
            .as_array()
            .unwrap()
            .iter()
            .map(|card| {
                assert!(card["view"].is_object(), "{}", card["name"]);
                card["name"].as_str().unwrap()
            })
            .collect();
        for name in [
            "expand/hue_rooms",
            "authored/every_element",
            "tolerant/unknown_element",
            "made/superseded",
        ] {
            assert!(names.contains(&name), "{name}");
        }
        assert_eq!(data["frames"].as_array().unwrap().len(), 3 * 2 * 2);
    }

    /// The apps show a head without a picture for a scene that has none, so
    /// nothing else would say that one was forgotten.
    #[test]
    fn every_scene_has_a_picture() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/scenes");
        let missing: Vec<String> = Scene::ALL
            .iter()
            .map(|scene| serde_json::to_value(scene).unwrap())
            .map(|name| format!("{}.webp", name.as_str().unwrap()))
            .filter(|name| !folder.join(name).is_file())
            .collect();
        assert!(
            missing.is_empty(),
            "assets/scenes has no {}",
            missing.join(", ")
        );
    }

    #[test]
    fn the_page_has_the_scenes_of_its_cards_and_no_others() {
        let data = data(&gallery(&["weather_days_and_hours"]).page().unwrap());
        let scenes = data["scenes"].as_object().unwrap();
        let names: Vec<&str> = scenes.keys().map(String::as_str).collect();
        assert_eq!(names, ["cloud", "cloud_night", "partly", "rain", "sun"]);
        for picture in scenes.values() {
            assert!(picture.as_str().unwrap().starts_with("data:image/webp;"));
        }
    }

    #[test]
    fn a_choice_narrows_the_page_or_is_refused() {
        let mut one = gallery(&["hue_rooms"]);
        one.palettes = vec!["#102030".into()];
        one.themes = vec!["dark".into()];
        one.widths = vec![500];
        let data = data(&one.page().unwrap());
        assert_eq!(data["frames"].as_array().unwrap().len(), 1);
        assert_eq!(data["frames"][0]["width"], 500);
        assert!(
            data["frames"][0]["style"]
                .as_str()
                .unwrap()
                .contains("--md-sys-color-primary")
        );
        for card in data["cards"].as_array().unwrap() {
            assert_eq!(card["kind"], "hue_rooms", "{}", card["name"]);
        }

        assert!(gallery(&["no such card"]).page().is_err());
        one.palettes = vec!["pink".into()];
        assert!(one.page().is_err());
        one.palettes.clear();
        one.themes = vec!["blue".into()];
        assert!(one.page().is_err());
    }
}
