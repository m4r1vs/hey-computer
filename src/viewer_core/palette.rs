//! Dynamic wallpaper palette (`~/.theme/palette.json`) and system dark-mode
//! (`~/.theme/mode` + the color scheme of GTK) resolution.
//!
//! # One color
//!
//! The first color of the wallpaper is the theme color, and the only one the window and its cards
//! have. It says what is chosen, active, running, new, a link or in need of attention; which of
//! them it is, a word or a symbol says. Only an error is red and only a success is green, and those
//! two are the same on every wallpaper. A red wallpaper makes `primary` look like `error`, one more
//! reason for the word or symbol. The file's second color is not used.
//!
//! # Material color roles
//!
//! [`WallpaperPalette::material_roles`] turns that color into Material 3 roles, as CSS variables
//! `--md-sys-color-<role>`. Each value is `light-dark(#light, #dark)`, because the palette is
//! written once on `<html>` and has to survive a change of the theme. Without a wallpaper palette
//! the block in `assets/viewer.css` applies; a test here keeps it equal to what this code computes.
//!
//! For the tints of the window `viewer.css` also has `primary`, `error` and `success` as triplets
//! (`--primary-color`, `--error-color`, `--success-color`), and a test holds those to the roles.
//!
//! The contrast is a property of the tones and holds for every wallpaper, but only for these pairs.
//! The tests check them, and the cards' CSS relies on them:
//!
//! - `on-X` on `X` and `on-X-container` on `X-container`, for `primary`, `secondary`, `error` and
//!   `success`: text (4.5:1), also under a state layer.
//! - `on-surface` (7:1) and `on-surface-variant` (4.5:1) on every surface. Under a state layer both
//!   keep 4.5:1.
//! - `X` itself as text: **only on `surface`, `surface-bright` and `surface-container-lowest` to
//!   `surface-container`**, where it keeps 4.5:1 under a state layer too. On
//!   `surface-container-high`, `surface-container-highest` and `surface-dim`, use `on-surface`.
//! - `primary`, `error` and `success` as text on the paper of the window (`--bg-color`,
//!   `--secondary-bg-color`), and there also on a tint of itself of 12 % at most.
//! - `inverse-on-surface` and `inverse-primary` on `inverse-surface`: text, without a state layer.
//! - `outline` on every surface: 3:1, enough for the edge of a control but not for text.
//! - `outline-variant` is decoration. Never let it be the only sign of a control or a state.
//!
//! A state layer is the color of the content over its background, at 10 % or less. None of this
//! holds on a see-through surface, so cards stay opaque in glass mode.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperPalette {
    /// The color as the file has it: to be named, not to be drawn with.
    pub primary_hex: String,
    /// The role `primary` by day and by night, as `r, g, b`.
    pub primary_light: String,
    pub primary_dark: String,
}

/// Parse `$HOME/.theme/palette.json`: `primary_rgb`, or else `primary_hex`.
pub fn parse_palette_json(raw: &str) -> Option<WallpaperPalette> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let obj = val.as_object()?;
    let text = |snake: &str, camel: &str| {
        obj.get(snake)
            .or_else(|| obj.get(camel))
            .and_then(Value::as_str)
    };

    let hex = text("primary_hex", "primaryHex").and_then(parse_hex_rgb);
    let primary = text("primary_rgb", "primaryRgb")
        .and_then(parse_rgb_triplet)
        .or(hex)?;
    let (r, g, b) = primary;
    let tint = Sources::from_theme_color(primary).primary;
    let triplet = |tone: f64| {
        let (r, g, b) = color_at_tone(tint, tone);
        format!("{r}, {g}, {b}")
    };
    Some(WallpaperPalette {
        primary_hex: format!("#{r:02x}{g:02x}{b:02x}"),
        primary_light: triplet(PRIMARY_TONES.0),
        primary_dark: triplet(PRIMARY_TONES.1),
    })
}

impl WallpaperPalette {
    /// Every Material role as a CSS variable name and its `light-dark(…)` value. The module header
    /// says which pairs are readable.
    pub fn material_roles(&self) -> Vec<(&'static str, String)> {
        // Always a color: `parse_palette_json` wrote it.
        let primary = parse_hex_rgb(&self.primary_hex).unwrap_or_default();
        let sources = Sources::from_theme_color(primary);
        material_roles(&sources, &sources)
    }
}

/// Concrete `#rrggbb` Material 3 tonal roles for native toolkits (GTK4) that do not
/// support CSS `light-dark(...)`. Uses the default Flexoki olive seed when `palette` is `None`.
pub fn resolved_material_roles(
    palette: Option<&WallpaperPalette>,
    dark: bool,
) -> Vec<(&'static str, String)> {
    let default_seed = if dark {
        (156, 206, 153)
    } else {
        (115, 132, 50)
    };
    let primary = palette
        .and_then(|p| parse_hex_rgb(&p.primary_hex))
        .unwrap_or(default_seed);
    let sources = Sources::from_theme_color(primary);
    MATERIAL_ROLES
        .iter()
        .map(|&(name, source, light_tone, dark_tone)| {
            let tone = if dark { dark_tone } else { light_tone };
            let (r, g, b) = color_at_tone(sources.tint(source), tone);
            (name, format!("#{r:02x}{g:02x}{b:02x}"))
        })
        .collect()
}

pub fn load_wallpaper_palette() -> Option<WallpaperPalette> {
    let home = dirs::home_dir()?;
    let raw = std::fs::read_to_string(home.join(".theme/palette.json")).ok()?;
    parse_palette_json(&raw)
}

pub fn detect_system_dark() -> bool {
    if let Some(home) = dirs::home_dir()
        && let Ok(mode) = std::fs::read_to_string(home.join(".theme/mode"))
    {
        let m = mode.trim();
        if m.eq_ignore_ascii_case("dark") {
            return true;
        }
        if m.eq_ignore_ascii_case("light") {
            return false;
        }
    }
    #[cfg(feature = "viewer")]
    {
        // The viewer asks before the application has started GTK, which panics.
        gtk4::init().is_ok()
            && gtk4::Settings::default()
                .is_some_and(|s| s.gtk_interface_color_scheme() == gtk4::InterfaceColorScheme::Dark)
    }
    #[cfg(not(feature = "viewer"))]
    {
        false
    }
}

fn parse_rgb_triplet(s: &str) -> Option<(u8, u8, u8)> {
    let mut parts = s.split(',');
    let r = parts.next()?.trim().parse::<u8>().ok()?;
    let g = parts.next()?.trim().parse::<u8>().ok()?;
    let b = parts.next()?.trim().parse::<u8>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((r, g, b))
}

fn parse_hex_rgb(s: &str) -> Option<(u8, u8, u8)> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

fn srgb_channel_linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Hue in degrees and chroma, both in OKLCH.
#[derive(Debug, Clone, Copy)]
struct Tint {
    hue: f64,
    chroma: f64,
}

/// What a role takes its hue and chroma from.
#[derive(Debug, Clone, Copy)]
enum Source {
    Primary,
    Secondary,
    Neutral,
    NeutralVariant,
    Error,
    Success,
}

#[derive(Debug, Clone, Copy)]
struct Sources {
    primary: Tint,
    secondary: Tint,
    neutral: Tint,
    neutral_variant: Tint,
}

impl Sources {
    fn from_theme_color(color: (u8, u8, u8)) -> Self {
        let main = oklch_tint(color);
        // A grey wallpaper gets grey cards, not the hue that rounding left in it.
        let colorful = colorfulness(color, main);
        let tint = |chroma: f64| Tint {
            hue: main.hue,
            chroma: chroma * colorful,
        };
        Self {
            primary: tint(main.chroma.clamp(0.09, 0.15)),
            secondary: tint(0.04),
            neutral: tint(0.012),
            neutral_variant: tint(0.02),
        }
    }

    fn tint(&self, source: Source) -> Tint {
        match source {
            Source::Primary => self.primary,
            Source::Secondary => self.secondary,
            Source::Neutral => self.neutral,
            Source::NeutralVariant => self.neutral_variant,
            Source::Error => Tint {
                hue: 27.0,
                chroma: 0.19,
            },
            Source::Success => Tint {
                hue: 148.0,
                chroma: 0.14,
            },
        }
    }
}

/// The tones of `primary` in light and in dark.
const PRIMARY_TONES: (f64, f64) = (40.0, 80.0);

/// The roles with their tones in light and in dark, from Material's baseline scheme.
#[rustfmt::skip]
const MATERIAL_ROLES: &[(&str, Source, f64, f64)] = &[
    ("--md-sys-color-primary", Source::Primary, PRIMARY_TONES.0, PRIMARY_TONES.1),
    ("--md-sys-color-on-primary", Source::Primary, 100.0, 20.0),
    ("--md-sys-color-primary-container", Source::Primary, 90.0, 30.0),
    ("--md-sys-color-on-primary-container", Source::Primary, 30.0, 90.0),
    ("--md-sys-color-secondary", Source::Secondary, 40.0, 80.0),
    ("--md-sys-color-on-secondary", Source::Secondary, 100.0, 20.0),
    ("--md-sys-color-secondary-container", Source::Secondary, 90.0, 30.0),
    ("--md-sys-color-on-secondary-container", Source::Secondary, 30.0, 90.0),
    ("--md-sys-color-error", Source::Error, 40.0, 80.0),
    ("--md-sys-color-on-error", Source::Error, 100.0, 20.0),
    ("--md-sys-color-error-container", Source::Error, 90.0, 30.0),
    ("--md-sys-color-on-error-container", Source::Error, 30.0, 90.0),
    ("--md-sys-color-success", Source::Success, 40.0, 80.0),
    ("--md-sys-color-on-success", Source::Success, 100.0, 20.0),
    ("--md-sys-color-success-container", Source::Success, 90.0, 30.0),
    ("--md-sys-color-on-success-container", Source::Success, 30.0, 90.0),
    ("--md-sys-color-surface", Source::Neutral, 98.0, 6.0),
    ("--md-sys-color-surface-dim", Source::Neutral, 87.0, 6.0),
    ("--md-sys-color-surface-bright", Source::Neutral, 98.0, 24.0),
    ("--md-sys-color-surface-container-lowest", Source::Neutral, 100.0, 4.0),
    ("--md-sys-color-surface-container-low", Source::Neutral, 96.0, 10.0),
    ("--md-sys-color-surface-container", Source::Neutral, 94.0, 12.0),
    ("--md-sys-color-surface-container-high", Source::Neutral, 92.0, 17.0),
    ("--md-sys-color-surface-container-highest", Source::Neutral, 90.0, 22.0),
    ("--md-sys-color-on-surface", Source::Neutral, 10.0, 90.0),
    ("--md-sys-color-on-surface-variant", Source::NeutralVariant, 30.0, 80.0),
    ("--md-sys-color-outline", Source::NeutralVariant, 50.0, 60.0),
    ("--md-sys-color-outline-variant", Source::NeutralVariant, 80.0, 30.0),
    ("--md-sys-color-inverse-surface", Source::Neutral, 20.0, 90.0),
    ("--md-sys-color-inverse-on-surface", Source::Neutral, 95.0, 20.0),
    ("--md-sys-color-inverse-primary", Source::Primary, 80.0, 40.0),
];

fn material_roles(light: &Sources, dark: &Sources) -> Vec<(&'static str, String)> {
    MATERIAL_ROLES
        .iter()
        .map(|&(name, source, light_tone, dark_tone)| {
            let (lr, lg, lb) = color_at_tone(light.tint(source), light_tone);
            let (dr, dg, db) = color_at_tone(dark.tint(source), dark_tone);
            (
                name,
                format!("light-dark(#{lr:02x}{lg:02x}{lb:02x}, #{dr:02x}{dg:02x}{db:02x})"),
            )
        })
        .collect()
}

fn oklch_tint((r, g, b): (u8, u8, u8)) -> Tint {
    let [r, g, b] = [r, g, b].map(srgb_channel_linear);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
    let b = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
    Tint {
        hue: b.atan2(a).to_degrees(),
        chroma: a.hypot(b),
    }
}

/// 0 for grey, 1 for a color whose hue can be trusted. OKLCH gives nearly black colors such as
/// `#010000` a visible chroma, hence the distance between the channels as well.
fn colorfulness((r, g, b): (u8, u8, u8), tint: Tint) -> f64 {
    let spread = f64::from(r.max(g).max(b) - r.min(g).min(b));
    (tint.chroma / 0.03).min(spread / 24.0).min(1.0)
}

fn oklch_to_linear_rgb(lightness: f64, Tint { hue, chroma }: Tint) -> [f64; 3] {
    let (sin, cos) = hue.to_radians().sin_cos();
    let (a, b) = (chroma * cos, chroma * sin);
    let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (lightness - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ]
}

/// The color with this hue whose luminance is that of the Material tone (CIE L*). Contrast is a
/// matter of luminance alone, so where sRGB has no such color the chroma gives way, never the tone.
fn color_at_tone(tint: Tint, tone: f64) -> (u8, u8, u8) {
    let luminance = if tone > 8.0 {
        ((tone + 16.0) / 116.0).powi(3)
    } else {
        tone / 903.3
    };
    let solve = |chroma: f64| {
        let tint = Tint { chroma, ..tint };
        let (mut low, mut high) = (0.0, 1.2);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            let [r, g, b] = oklch_to_linear_rgb(middle, tint);
            if 0.2126 * r + 0.7152 * g + 0.0722 * b < luminance {
                low = middle;
            } else {
                high = middle;
            }
        }
        oklch_to_linear_rgb(high, tint)
    };
    let in_gamut = |rgb: &[f64; 3]| rgb.iter().all(|c| (-1e-4..=1.0 + 1e-4).contains(c));

    let mut rgb = solve(tint.chroma);
    if !in_gamut(&rgb) {
        rgb = solve(0.0);
        let (mut low, mut high) = (0.0, tint.chroma);
        for _ in 0..12 {
            let middle = (low + high) / 2.0;
            let candidate = solve(middle);
            if in_gamut(&candidate) {
                low = middle;
                rgb = candidate;
            } else {
                high = middle;
            }
        }
    }
    let [r, g, b] = rgb.map(linear_channel_srgb);
    (r, g, b)
}

fn linear_channel_srgb(v: f64) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let encoded = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    type Rgb = (u8, u8, u8);
    type Scheme = HashMap<&'static str, Rgb>;

    const ACCENTS: [&str; 4] = ["primary", "secondary", "error", "success"];
    /// Where an accent may be used as text.
    const ACCENT_TEXT_SURFACES: [&str; 5] = [
        "surface",
        "surface-bright",
        "surface-container-lowest",
        "surface-container-low",
        "surface-container",
    ];
    const OTHER_SURFACES: [&str; 3] = [
        "surface-dim",
        "surface-container-high",
        "surface-container-highest",
    ];

    fn palette((r, g, b): Rgb) -> WallpaperPalette {
        let raw = serde_json::json!({ "primary_hex": format!("#{r:02x}{g:02x}{b:02x}") });
        parse_palette_json(&raw.to_string()).expect("a palette")
    }

    /// Reads the CSS values back, so that the tests see what the page gets.
    fn schemes(roles: &[(&'static str, String)]) -> [Scheme; 2] {
        let mut out = [Scheme::new(), Scheme::new()];
        for (name, value) in roles {
            let role = name.strip_prefix("--md-sys-color-").expect("the prefix");
            let (light, dark) = value
                .strip_prefix("light-dark(")
                .and_then(|v| v.strip_suffix(')'))
                .and_then(|v| v.split_once(", "))
                .expect("a light-dark() value");
            out[0].insert(role, parse_hex_rgb(light).expect("a light color"));
            out[1].insert(role, parse_hex_rgb(dark).expect("a dark color"));
        }
        out
    }

    /// A grid with every corner of sRGB, greys, almost greys, almost black and white, and noise.
    fn seeds() -> Vec<Rgb> {
        let steps = [0u8, 51, 102, 153, 204, 255];
        let mut colors: Vec<Rgb> = Vec::new();
        for r in steps {
            for g in steps {
                colors.extend(steps.map(|b| (r, g, b)));
            }
        }
        colors.extend((0..=255).step_by(15).map(|v| (v, v, v)));
        colors.extend([
            (1, 0, 0),
            (0, 0, 1),
            (3, 1, 1),
            (20, 0, 0),
            (0, 12, 30),
            (128, 130, 128),
            (140, 128, 120),
            (255, 254, 250),
            (250, 255, 255),
            (129, 145, 63),
            (90, 10, 10),
            (242, 210, 75),
        ]);
        let mut state = 0x2545_f491_u32;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        colors.extend((0..150).map(|_| (noise(), noise(), noise())));
        colors
    }

    fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
        0.2126 * srgb_channel_linear(r)
            + 0.7152 * srgb_channel_linear(g)
            + 0.0722 * srgb_channel_linear(b)
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let a = relative_luminance(a.0, a.1, a.2);
        let b = relative_luminance(b.0, b.1, b.2);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// `background` under a state layer of `content`.
    fn pressed(background: Rgb, content: Rgb) -> Rgb {
        let mix = |b: u8, c: u8| (f64::from(b) * 0.9 + f64::from(c) * 0.1).round() as u8;
        (
            mix(background.0, content.0),
            mix(background.1, content.1),
            mix(background.2, content.2),
        )
    }

    /// The lowest contrast of each group of pairs, and where it was found.
    #[derive(Default)]
    struct Lowest(HashMap<&'static str, (f64, String)>);

    impl Lowest {
        fn see(&mut self, group: &'static str, ratio: f64, place: impl Fn() -> String) {
            match self.0.get(group) {
                Some((lowest, _)) if *lowest <= ratio => {}
                _ => {
                    self.0.insert(group, (ratio, place()));
                }
            }
        }
    }

    #[test]
    fn material_pairs_stay_readable_for_every_wallpaper() {
        let mut lowest = Lowest::default();
        for color in seeds() {
            let roles = palette(color).material_roles();
            for (theme, scheme) in ["light", "dark"].into_iter().zip(schemes(&roles)) {
                let mut see = |group, content: &str, background: &str, state_layer: bool| {
                    let (c, mut b) = (scheme[content], scheme[background]);
                    if state_layer {
                        b = pressed(b, c);
                    }
                    lowest.see(group, contrast(c, b), || {
                        format!("{content} on {background}, {theme}, {color:?}")
                    });
                };
                for x in ACCENTS {
                    let container = format!("{x}-container");
                    for (group, layer) in [("on-X", false), ("on-X, state layer", true)] {
                        see(group, &format!("on-{x}"), x, layer);
                        see(group, &format!("on-{container}"), &container, layer);
                    }
                    for surface in ACCENT_TEXT_SURFACES {
                        see("X as text", x, surface, false);
                        see("X as text, state layer", x, surface, true);
                    }
                }
                for surface in ACCENT_TEXT_SURFACES.into_iter().chain(OTHER_SURFACES) {
                    let variant = "on-surface-variant";
                    see("on-surface", "on-surface", surface, false);
                    see("on-surface, state layer", "on-surface", surface, true);
                    see("on-surface-variant", variant, surface, false);
                    see("on-surface-variant, state layer", variant, surface, true);
                    see("outline", "outline", surface, false);
                }
                see("inverse", "inverse-on-surface", "inverse-surface", false);
                see("inverse", "inverse-primary", "inverse-surface", false);
            }
        }

        let mut groups: Vec<_> = lowest.0.iter().collect();
        groups.sort_by_key(|(group, _)| **group);
        for (group, (ratio, place)) in groups {
            println!("{group}: {ratio:.2} ({place})");
            let needed = match *group {
                "on-surface" => 7.0,
                "outline" => 3.0,
                _ => 4.5,
            };
            assert!(*ratio >= needed, "{group}: {ratio:.2} for {place}");
        }
    }

    #[test]
    fn material_colors_have_the_tone_of_their_role() {
        for color in seeds() {
            let schemes = schemes(&palette(color).material_roles());
            for &(name, _, light, dark) in MATERIAL_ROLES {
                let role = name.strip_prefix("--md-sys-color-").expect("the prefix");
                for (scheme, wanted) in schemes.iter().zip([light, dark]) {
                    let (r, g, b) = scheme[role];
                    let y = relative_luminance(r, g, b);
                    let tone = if y > 0.008856 {
                        116.0 * y.cbrt() - 16.0
                    } else {
                        903.3 * y
                    };
                    assert!(
                        (tone - wanted).abs() <= 0.5,
                        "{role} has tone {tone:.2}, not {wanted}, for {color:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn material_surfaces_follow_the_wallpaper_and_grey_stays_grey() {
        let surface = |color| {
            let [light, _] = schemes(&palette(color).material_roles());
            light["surface-container"]
        };
        let (r, g, b) = surface((32, 94, 166));
        assert!(b > g && g > r, "blue: {r} {g} {b}");
        let (r, g, b) = surface((175, 48, 41));
        assert!(r > g && r > b, "red: {r} {g} {b}");

        for grey in [(0, 0, 0), (1, 0, 0), (128, 128, 128), (255, 255, 255)] {
            for scheme in schemes(&palette(grey).material_roles()) {
                for role in ["primary", "secondary", "surface-container"] {
                    let (r, g, b) = scheme[role];
                    let spread = r.max(g).max(b) - r.min(g).min(b);
                    assert!(spread <= 8, "{role} for {grey:?}: {r} {g} {b}");
                }
            }
        }
    }

    #[test]
    fn red_and_green_are_the_same_on_every_wallpaper() {
        let fixed = |roles: Vec<(&'static str, String)>| -> Vec<(&'static str, String)> {
            roles
                .into_iter()
                .filter(|(name, _)| ["error", "success"].iter().any(|tone| name.contains(tone)))
                .collect()
        };
        let expected = fixed(palette((0, 0, 0)).material_roles());
        assert_eq!(expected.len(), 8);
        for color in seeds() {
            assert_eq!(fixed(palette(color).material_roles()), expected);
        }
    }

    /// The colors of the window: `--bg-color: 242, 240, 229;` in a block of `viewer.css`.
    fn window_color(block: &str, name: &str) -> Rgb {
        let (_, value) = block
            .split_once(&format!("{name}:"))
            .unwrap_or_else(|| panic!("{name} in {block:.60}"));
        let value = value.split_once(';').expect("its end").0;
        // The theme color has the wallpaper's as a variable, and its own behind that.
        let value = value
            .rsplit_once("light, ")
            .or_else(|| value.rsplit_once("dark, "))
            .map_or(value, |(_, own)| own.trim_end_matches(')'));
        parse_rgb_triplet(value).unwrap_or_else(|| panic!("{name}: {value}"))
    }

    /// The blocks of `viewer.css` that have the colors of the window, and whether by night.
    fn window_blocks() -> Vec<(bool, &'static str)> {
        const CSS: &str = include_str!("../../assets/viewer.css");
        let block = |selector: &str| {
            let (_, rest) = CSS
                .split_once(selector)
                .unwrap_or_else(|| panic!("{selector}"));
            rest.split_once('}').expect("its end").0
        };
        vec![
            (false, block("[data-theme=\"light\"] {")),
            (
                true,
                block("[data-theme=\"auto\"][data-system-dark=\"true\"] {"),
            ),
            (
                true,
                block("[data-theme=\"auto\"]:not([data-system-dark=\"false\"]) {"),
            ),
            (false, block(":root[data-glass] {")),
            (
                true,
                block(":root[data-glass][data-theme=\"auto\"][data-system-dark=\"true\"] {"),
            ),
            (
                true,
                block(
                    ":root[data-glass]:not([data-theme=\"light\"]):not([data-system-dark=\"false\"]) {",
                ),
            ),
        ]
    }

    /// The most that a tint of a color may cover where the color is also the text.
    const TINT: f64 = 0.12;

    #[test]
    fn the_theme_color_reads_on_the_paper_of_the_window() {
        let tinted = |paper: Rgb, color: Rgb| {
            let mix =
                |p: u8, c: u8| (f64::from(p) * (1.0 - TINT) + f64::from(c) * TINT).round() as u8;
            (
                mix(paper.0, color.0),
                mix(paper.1, color.1),
                mix(paper.2, color.2),
            )
        };
        let mut lowest = (f64::MAX, String::new());
        for seed in seeds() {
            let palette = palette(seed);
            let schemes = schemes(&palette.material_roles());
            for (dark, block) in window_blocks() {
                let scheme = &schemes[usize::from(dark)];
                let own = [&palette.primary_light, &palette.primary_dark][usize::from(dark)];
                assert_eq!(parse_rgb_triplet(own), Some(scheme["primary"]), "{seed:?}");
                for paper in ["--bg-color", "--secondary-bg-color"] {
                    let paper_color = window_color(block, paper);
                    for role in ["primary", "error", "success"] {
                        let color = scheme[role];
                        for below in [paper_color, tinted(paper_color, color)] {
                            let ratio = contrast(color, below);
                            if ratio < lowest.0 {
                                lowest = (ratio, format!("{role} on {paper}, {dark}, {seed:?}"));
                            }
                        }
                    }
                }
            }
        }
        println!("{:.2} ({})", lowest.0, lowest.1);
        assert!(lowest.0 >= 4.5, "{:.2} for {}", lowest.0, lowest.1);
    }

    /// Every tint in the stylesheet stays within what the test above covers.
    #[test]
    fn stylesheet_has_no_stronger_tint_below_text_of_the_same_color() {
        let css = include_str!("../../assets/viewer.css");
        // These are marks behind words that keep the color of the text around them.
        let marks = ["::selection {", ".drawer-search-hit {"];
        for color in ["primary", "error", "success"] {
            let start = format!("background-color: rgba(var(--{color}-color), ");
            for (at, _) in css.match_indices(&start) {
                let selector = css[..at]
                    .rsplit_once('{')
                    .map(|(before, _)| before.rsplit('}').next().unwrap_or(before).trim())
                    .unwrap_or_default();
                if marks.iter().any(|m| m.trim_end_matches(" {") == selector) {
                    continue;
                }
                let value = css[at + start.len()..].split_once(')').expect("its end").0;
                let value: f64 = value.parse().expect("an opacity");
                assert!(value <= TINT, "{selector}: {value}");
            }
        }
    }

    /// What the window has besides the roles: `primary`, `error` and `success` as triplets.
    #[test]
    fn stylesheet_has_the_triplets_of_the_roles() {
        let fallback =
            [FALLBACK.0, FALLBACK.1].map(|color| schemes(&palette(color).material_roles()));
        // Glass only changes the paper.
        for (dark, block) in window_blocks()
            .into_iter()
            .filter(|(_, block)| !block.contains("--page-opacity"))
        {
            let scheme = &fallback[usize::from(dark)][usize::from(dark)];
            for role in ["primary", "error", "success"] {
                assert_eq!(
                    window_color(block, &format!("--{role}-color")),
                    scheme[role],
                    "{role}, dark: {dark}"
                );
            }
            let theme = if dark { "dark" } else { "light" };
            assert!(block.contains(&format!("--primary-color: var(--primary-{theme}, ")));
        }
    }

    /// The theme color without a wallpaper: olive by day, sage by night.
    const FALLBACK: (Rgb, Rgb) = ((115, 132, 50), (156, 206, 153));

    #[test]
    fn stylesheet_has_the_material_roles_for_a_page_without_a_wallpaper() {
        let css = include_str!("../../assets/viewer.css");
        let roles = material_roles(
            &Sources::from_theme_color(FALLBACK.0),
            &Sources::from_theme_color(FALLBACK.1),
        );
        let mut expected = String::from(":root {\n");
        for (name, value) in &roles {
            expected.push_str(&format!("  {name}: {value};\n"));
        }
        expected.push_str("}\n");
        assert!(
            css.contains(&expected),
            "assets/viewer.css needs this block:\n{expected}"
        );
        assert_eq!(css.matches("--md-sys-color-surface:").count(), 1);
    }

    #[test]
    fn parses_the_first_color_in_snake_and_camel_case() {
        let both = parse_palette_json(
            r##"{"primary_hex":"#205EA6","secondary_hex":"#24837B","primary_rgb":"32, 94, 166","secondary_rgb":"36, 131, 123"}"##,
        )
        .expect("a palette");
        assert_eq!(both, palette((32, 94, 166)));
        assert_eq!(both.primary_hex, "#205ea6");

        let hex_only = parse_palette_json(r##"{"primaryHex":"#D0A215"}"##).expect("a palette");
        assert_eq!(hex_only, palette((208, 162, 21)));
        assert_ne!(hex_only.primary_light, hex_only.primary_dark);

        assert!(parse_palette_json("not json").is_none());
        assert!(parse_palette_json(r#"{"primary_rgb":"32, 94"}"#).is_none());
    }
}
