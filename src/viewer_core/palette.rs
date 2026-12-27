//! Dynamic wallpaper palette (`~/.theme/palette.json`) and system dark-mode
//! (`~/.theme/mode` + optional GTK `gtk-application-prefer-dark-theme`) resolution.
//!
//! # Material color roles
//!
//! [`WallpaperPalette::material_roles`] turns the wallpaper's two colors into the Material 3 roles
//! of the Linux widget cards, as CSS variables `--md-sys-color-<role>`. Each value is
//! `light-dark(#light, #dark)`, because the palette is written once on `<html>` and has to survive
//! a change of the theme. Without a wallpaper palette the block in `assets/viewer.css` applies; a
//! test here keeps it equal to what this code computes.
//!
//! The contrast is a property of the tones and holds for every wallpaper, but only for these pairs.
//! The tests check them, and the cards' CSS relies on them:
//!
//! - `on-X` on `X` and `on-X-container` on `X-container`, for `primary`, `secondary`, `tertiary`,
//!   `error`, `success` and `warning`: text (4.5:1), also under a state layer.
//! - `on-surface` (7:1) and `on-surface-variant` (4.5:1) on every surface. Under a state layer both
//!   keep 4.5:1.
//! - `X` itself as text: **only on `surface`, `surface-bright` and `surface-container-lowest` to
//!   `surface-container`**, where it keeps 4.5:1 under a state layer too. On
//!   `surface-container-high`, `surface-container-highest` and `surface-dim`, use `on-surface`.
//! - `inverse-on-surface` and `inverse-primary` on `inverse-surface`: text, without a state layer.
//! - `outline` on every surface: 3:1, enough for the edge of a control but not for text.
//! - `outline-variant` is decoration. Never let it be the only sign of a control or a state.
//!
//! A state layer is the color of the content over its background, at 10 % or less. None of this
//! holds on a see-through surface, so cards stay opaque in glass mode.
//!
//! `error`, `success` and `warning` do not follow the wallpaper. A red wallpaper still makes
//! `primary` look like `error`, so a tone needs an icon or a word beside its color.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperPalette {
    pub primary_hex: String,
    pub secondary_hex: String,
    pub primary_rgb: String,
    pub secondary_rgb: String,
    pub on_primary_hex: String,
}

/// Parse `$HOME/.theme/palette.json` (`primary_rgb` / `secondary_rgb` with hex
/// fallback) and compute WCAG 2.1 relative luminance for `on_primary_hex`.
pub fn parse_palette_json(raw: &str) -> Option<WallpaperPalette> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let obj = val.as_object()?;

    let p_hex_raw = obj
        .get("primary_hex")
        .or_else(|| obj.get("primaryHex"))
        .and_then(Value::as_str);
    let s_hex_raw = obj
        .get("secondary_hex")
        .or_else(|| obj.get("secondaryHex"))
        .and_then(Value::as_str);
    let p_rgb_raw = obj
        .get("primary_rgb")
        .or_else(|| obj.get("primaryRgb"))
        .and_then(Value::as_str);
    let s_rgb_raw = obj
        .get("secondary_rgb")
        .or_else(|| obj.get("secondaryRgb"))
        .and_then(Value::as_str);

    let (pr, pg, pb) = p_rgb_raw
        .and_then(parse_rgb_triplet)
        .or_else(|| p_hex_raw.and_then(parse_hex_rgb))?;
    let (sr, sg, sb) = s_rgb_raw
        .and_then(parse_rgb_triplet)
        .or_else(|| s_hex_raw.and_then(parse_hex_rgb))?;

    let primary_hex = p_hex_raw
        .and_then(normalize_hex_color)
        .unwrap_or_else(|| format!("#{pr:02x}{pg:02x}{pb:02x}"));
    let secondary_hex = s_hex_raw
        .and_then(normalize_hex_color)
        .unwrap_or_else(|| format!("#{sr:02x}{sg:02x}{sb:02x}"));

    let lum = relative_luminance(pr, pg, pb);
    // WCAG 2.1 relative-luminance crossover against Flexoki ink `#100F0F` vs `#FFFCF0`.
    let on_primary_hex = if lum > 0.179 {
        "#100F0F".to_string()
    } else {
        "#FFFCF0".to_string()
    };

    Some(WallpaperPalette {
        primary_hex,
        secondary_hex,
        primary_rgb: format!("{pr}, {pg}, {pb}"),
        secondary_rgb: format!("{sr}, {sg}, {sb}"),
        on_primary_hex,
    })
}

impl WallpaperPalette {
    /// Every Material role as a CSS variable name and its `light-dark(…)` value. The module header
    /// says which pairs are readable.
    pub fn material_roles(&self) -> Vec<(&'static str, String)> {
        // Always a triplet: `parse_palette_json` wrote it.
        let primary = parse_rgb_triplet(&self.primary_rgb).unwrap_or_default();
        let secondary = parse_rgb_triplet(&self.secondary_rgb).unwrap_or(primary);
        let sources = Sources::from_wallpaper(primary, secondary);
        material_roles(&sources, &sources)
    }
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
            && gtk4::Settings::default().is_some_and(|s| s.is_gtk_application_prefer_dark_theme())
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

fn normalize_hex_color(s: &str) -> Option<String> {
    let (r, g, b) = parse_hex_rgb(s)?;
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

fn srgb_channel_linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
    0.2126 * srgb_channel_linear(r)
        + 0.7152 * srgb_channel_linear(g)
        + 0.0722 * srgb_channel_linear(b)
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
    Tertiary,
    Neutral,
    NeutralVariant,
    Error,
    Success,
    Warning,
}

#[derive(Debug, Clone, Copy)]
struct Sources {
    primary: Tint,
    secondary: Tint,
    tertiary: Tint,
    neutral: Tint,
    neutral_variant: Tint,
}

impl Sources {
    fn from_wallpaper(primary: (u8, u8, u8), secondary: (u8, u8, u8)) -> Self {
        let main = oklch_tint(primary);
        let other = oklch_tint(secondary);
        // A grey wallpaper gets grey cards, not the hue that rounding left in it.
        let color = colorfulness(primary, main);
        let tint = |hue: f64, chroma: f64| Tint {
            hue,
            chroma: chroma * color,
        };
        let tertiary = if colorfulness(secondary, other) < 1.0 {
            // Material's own choice when there is no second color.
            tint(main.hue + 60.0, 0.07)
        } else {
            Tint {
                hue: other.hue,
                chroma: other.chroma.clamp(0.07, 0.12),
            }
        };
        Self {
            primary: tint(main.hue, main.chroma.clamp(0.09, 0.15)),
            secondary: tint(main.hue, 0.04),
            tertiary,
            neutral: tint(main.hue, 0.012),
            neutral_variant: tint(main.hue, 0.02),
        }
    }

    fn tint(&self, source: Source) -> Tint {
        match source {
            Source::Primary => self.primary,
            Source::Secondary => self.secondary,
            Source::Tertiary => self.tertiary,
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
            // More yellow than Material's amber: as a pale container that one is too close to
            // the pink of `error-container`.
            Source::Warning => Tint {
                hue: 85.0,
                chroma: 0.15,
            },
        }
    }
}

/// The roles with their tones in light and in dark, from Material's baseline scheme.
#[rustfmt::skip]
const MATERIAL_ROLES: &[(&str, Source, f64, f64)] = &[
    ("--md-sys-color-primary", Source::Primary, 40.0, 80.0),
    ("--md-sys-color-on-primary", Source::Primary, 100.0, 20.0),
    ("--md-sys-color-primary-container", Source::Primary, 90.0, 30.0),
    ("--md-sys-color-on-primary-container", Source::Primary, 30.0, 90.0),
    ("--md-sys-color-secondary", Source::Secondary, 40.0, 80.0),
    ("--md-sys-color-on-secondary", Source::Secondary, 100.0, 20.0),
    ("--md-sys-color-secondary-container", Source::Secondary, 90.0, 30.0),
    ("--md-sys-color-on-secondary-container", Source::Secondary, 30.0, 90.0),
    ("--md-sys-color-tertiary", Source::Tertiary, 40.0, 80.0),
    ("--md-sys-color-on-tertiary", Source::Tertiary, 100.0, 20.0),
    ("--md-sys-color-tertiary-container", Source::Tertiary, 90.0, 30.0),
    ("--md-sys-color-on-tertiary-container", Source::Tertiary, 30.0, 90.0),
    ("--md-sys-color-error", Source::Error, 40.0, 80.0),
    ("--md-sys-color-on-error", Source::Error, 100.0, 20.0),
    ("--md-sys-color-error-container", Source::Error, 90.0, 30.0),
    ("--md-sys-color-on-error-container", Source::Error, 30.0, 90.0),
    ("--md-sys-color-success", Source::Success, 40.0, 80.0),
    ("--md-sys-color-on-success", Source::Success, 100.0, 20.0),
    ("--md-sys-color-success-container", Source::Success, 90.0, 30.0),
    ("--md-sys-color-on-success-container", Source::Success, 30.0, 90.0),
    ("--md-sys-color-warning", Source::Warning, 40.0, 80.0),
    ("--md-sys-color-on-warning", Source::Warning, 100.0, 20.0),
    ("--md-sys-color-warning-container", Source::Warning, 90.0, 30.0),
    ("--md-sys-color-on-warning-container", Source::Warning, 30.0, 90.0),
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

    const ACCENTS: [&str; 6] = [
        "primary",
        "secondary",
        "tertiary",
        "error",
        "success",
        "warning",
    ];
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

    fn palette(primary: Rgb, secondary: Rgb) -> WallpaperPalette {
        let hex = |(r, g, b): Rgb| format!("#{r:02x}{g:02x}{b:02x}");
        let raw = serde_json::json!({
            "primary_hex": hex(primary),
            "secondary_hex": hex(secondary),
        });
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
    fn seeds() -> Vec<(Rgb, Rgb)> {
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
        ]);
        let mut state = 0x2545_f491_u32;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        colors.extend((0..150).map(|_| (noise(), noise(), noise())));
        let n = colors.len();
        (0..n)
            .map(|i| (colors[i], colors[(i * 37 + 11) % n]))
            .collect()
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
        for (primary, secondary) in seeds() {
            let roles = palette(primary, secondary).material_roles();
            for (theme, scheme) in ["light", "dark"].into_iter().zip(schemes(&roles)) {
                let mut see = |group, content: &str, background: &str, state_layer: bool| {
                    let (c, mut b) = (scheme[content], scheme[background]);
                    if state_layer {
                        b = pressed(b, c);
                    }
                    lowest.see(group, contrast(c, b), || {
                        format!("{content} on {background}, {theme}, {primary:?} {secondary:?}")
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
        for (primary, secondary) in seeds() {
            let schemes = schemes(&palette(primary, secondary).material_roles());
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
                        "{role} has tone {tone:.2}, not {wanted}, for {primary:?} {secondary:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn material_surfaces_follow_the_wallpaper_and_grey_stays_grey() {
        let surface = |primary| {
            let [light, _] = schemes(&palette(primary, primary).material_roles());
            light["surface-container"]
        };
        let (r, g, b) = surface((32, 94, 166));
        assert!(b > g && g > r, "blue: {r} {g} {b}");
        let (r, g, b) = surface((175, 48, 41));
        assert!(r > g && r > b, "red: {r} {g} {b}");

        for grey in [(0, 0, 0), (1, 0, 0), (128, 128, 128), (255, 255, 255)] {
            for scheme in schemes(&palette(grey, grey).material_roles()) {
                for role in ["primary", "tertiary", "surface-container"] {
                    let (r, g, b) = scheme[role];
                    let spread = r.max(g).max(b) - r.min(g).min(b);
                    assert!(spread <= 8, "{role} for {grey:?}: {r} {g} {b}");
                }
            }
        }

        // The second color of the wallpaper is the tertiary one.
        let [light, _] = schemes(&palette((32, 94, 166), (175, 48, 41)).material_roles());
        let (r, g, b) = light["tertiary"];
        assert!(r > g && r > b, "tertiary: {r} {g} {b}");
    }

    #[test]
    fn material_warnings_look_the_same_on_every_wallpaper() {
        fn oklab((r, g, b): Rgb) -> [f64; 3] {
            let [lr, lg, lb] = [r, g, b].map(srgb_channel_linear);
            let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
            let m = (0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb).cbrt();
            let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();
            let Tint { hue, chroma } = oklch_tint((r, g, b));
            let (sin, cos) = hue.to_radians().sin_cos();
            [
                0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
                chroma * cos,
                chroma * sin,
            ]
        }

        let fixed = |roles: Vec<(&'static str, String)>| -> Vec<(&'static str, String)> {
            roles
                .into_iter()
                .filter(|(name, _)| {
                    ["error", "success", "warning"]
                        .iter()
                        .any(|tone| name.contains(tone))
                })
                .collect()
        };
        let expected = fixed(palette((0, 0, 0), (0, 0, 0)).material_roles());
        assert_eq!(expected.len(), 12);
        for (primary, secondary) in seeds() {
            assert_eq!(
                fixed(palette(primary, secondary).material_roles()),
                expected
            );
        }

        for scheme in schemes(&expected) {
            for (a, b) in [
                ("error", "warning"),
                ("error", "success"),
                ("success", "warning"),
            ] {
                for suffix in ["", "-container"] {
                    let [x, y] = [a, b].map(|t| oklab(scheme[format!("{t}{suffix}").as_str()]));
                    let distance =
                        ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2))
                            .sqrt();
                    assert!(
                        distance >= 0.07,
                        "{a}{suffix} and {b}{suffix}: {distance:.3}"
                    );
                }
            }
        }
    }

    /// The page without a wallpaper palette: the accents that `viewer.css` has by day and by night.
    #[test]
    fn stylesheet_has_the_material_roles_of_its_own_accents() {
        let css = include_str!("../../assets/viewer.css");
        let accents = |selector: &str| {
            let block = css.split_once(selector).expect("the theme's block").1;
            let color = |name: &str| {
                let value = block.split_once(name).expect("the variable").1;
                parse_rgb_triplet(value.split_once(';').expect("its end").0).expect("a color")
            };
            Sources::from_wallpaper(color("--primary-color:"), color("--secondary-color:"))
        };
        let roles = material_roles(
            &accents("[data-theme=\"light\"] {"),
            &accents("[data-theme=\"dark\"],"),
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
    fn parses_snake_and_camel_palettes_with_wcag_contrast() {
        let dark_primary = parse_palette_json(
            r##"{"primary_hex":"#205EA6","secondary_hex":"#24837B","primary_rgb":"32, 94, 166","secondary_rgb":"36, 131, 123"}"##,
        )
        .expect("dark primary palette");
        assert_eq!(dark_primary.primary_hex, "#205ea6");
        assert_eq!(dark_primary.secondary_hex, "#24837b");
        assert_eq!(dark_primary.primary_rgb, "32, 94, 166");
        assert_eq!(dark_primary.on_primary_hex, "#FFFCF0");

        let bright_primary =
            parse_palette_json(r##"{"primaryHex":"#D0A215","secondaryHex":"#879A39"}"##)
                .expect("bright primary palette");
        assert_eq!(bright_primary.primary_rgb, "208, 162, 21");
        assert_eq!(bright_primary.secondary_rgb, "135, 154, 57");
        assert_eq!(bright_primary.on_primary_hex, "#100F0F");

        assert!(parse_palette_json("not json").is_none());
        assert!(parse_palette_json(r#"{"primary_rgb":"32, 94"}"#).is_none());
    }
}
