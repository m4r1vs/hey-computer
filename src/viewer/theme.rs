//! Material Design 3 Expressive GTK4 theme engine for `hey-computer-viewer`.
//!
//! The app has the colors of the desktop ([`DesktopTheme`]) and its font, so that
//! it looks like the shell around it. Answers, rendered by
//! `markdown-reformed-gtk4`, have the warm paper and the ink of
//! [`crate::viewer_core::palette`], which is also what the app falls back
//! to without a theme of the desktop.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::look::{Rgba, turn};
use crate::viewer_core::palette::{WallpaperPalette, resolved_material_roles};
use markdown_reformed_gtk4::Palette as MarkdownPalette;

use super::motion::SPEED;
use super::nav::SwitcherColors;
use super::paint::rgba;

/// Build a [`MarkdownPalette`] matching the active mode and wallpaper palette.
pub fn markdown_palette(palette: Option<&WallpaperPalette>, dark: bool) -> MarkdownPalette {
    let roles: HashMap<&'static str, String> =
        resolved_material_roles(palette, dark).into_iter().collect();
    let get = |k: &str, fallback: &str| {
        roles
            .get(k)
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    };
    MarkdownPalette {
        dark,
        primary: get(
            "--md-sys-color-primary",
            if dark { "#879A39" } else { "#66800B" },
        ),
        on_surface: get(
            "--md-sys-color-on-surface",
            if dark { "#CECDC3" } else { "#100F0F" },
        ),
        on_surface_variant: get(
            "--md-sys-color-on-surface-variant",
            if dark { "#878580" } else { "#575653" },
        ),
        error: get(
            "--md-sys-color-error",
            if dark { "#D14D41" } else { "#AF3029" },
        ),
        find_fg: get(
            "--md-sys-color-on-secondary-container",
            if dark { "#E6E4D9" } else { "#100F0F" },
        ),
        find_bg: get(
            "--md-sys-color-secondary-container",
            if dark { "#4E4C3C" } else { "#E6DFC5" },
        ),
        find_active_fg: get(
            "--md-sys-color-on-primary",
            if dark { "#100F0F" } else { "#FFFCF0" },
        ),
        find_active_bg: get(
            "--md-sys-color-primary",
            if dark { "#9CCE99" } else { "#738432" },
        ),
    }
}

/// The colors of the desktop, by their role and without a prefix.
type Roles = HashMap<String, String>;

/// `~/.theme/theme.json`: the colors that the shell and every app of the desktop
/// take. The app takes them too, while answers keep the paper and the ink of
/// `palette.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub struct DesktopTheme {
    #[serde(default)]
    light: Roles,
    #[serde(default)]
    dark: Roles,
    /// What the window of an app has instead of a panel of the shell.
    #[serde(default)]
    window: WindowTheme,
}

/// The background of the terminal, and the surfaces that fit on it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
struct WindowTheme {
    #[serde(default)]
    light: Roles,
    #[serde(default)]
    dark: Roles,
}

impl DesktopTheme {
    /// `None` if it is no theme. What is no color is left out, as it would go
    /// into the style sheet.
    pub fn parse(raw: &str) -> Option<Self> {
        let mut theme: Self = serde_json::from_str(raw).ok()?;
        for roles in [
            &mut theme.light,
            &mut theme.dark,
            &mut theme.window.light,
            &mut theme.window.dark,
        ] {
            roles.retain(|role, color| {
                role.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                    && color.strip_prefix('#').is_some_and(|hex| {
                        hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit())
                    })
            });
        }
        let known = |roles: &Roles| roles.contains_key("surface") && roles.contains_key("primary");
        (known(&theme.light) && known(&theme.dark)).then_some(theme)
    }

    pub fn load() -> Option<Self> {
        let path = dirs::home_dir()?.join(".theme/theme.json");
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }
}

/// The colors of the app: those of the desktop, and what it does not name from
/// the wallpaper.
pub fn app_roles(
    desktop: Option<&DesktopTheme>,
    palette: Option<&WallpaperPalette>,
    dark: bool,
) -> Roles {
    let mut roles: Roles = resolved_material_roles(palette, dark)
        .into_iter()
        .map(|(name, color)| {
            let short = name.strip_prefix("--md-sys-color-").unwrap_or(name);
            (short.to_string(), color)
        })
        .collect();
    if let Some(desktop) = desktop {
        let own = if dark { &desktop.dark } else { &desktop.light };
        roles.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    // The second color of the wallpaper is only in the theme of the desktop
    for (second, first) in [
        ("tertiary-container", "primary-container"),
        ("on-tertiary-container", "on-primary-container"),
    ] {
        if let Some(color) = roles.get(first).cloned() {
            roles.entry(second.to_string()).or_insert(color);
        }
    }
    roles
}

/// The colors of the window: those of the app on the background of the terminal.
pub fn window_roles(
    desktop: Option<&DesktopTheme>,
    palette: Option<&WallpaperPalette>,
    dark: bool,
) -> Roles {
    let mut roles = app_roles(desktop, palette, dark);
    if let Some(DesktopTheme { window, .. }) = desktop {
        let own = if dark { &window.dark } else { &window.light };
        roles.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    roles
}

/// The color of a role, for what paints itself: the wave and the face.
pub fn role(roles: &Roles, name: &str) -> Rgba {
    roles
        .get(name)
        .and_then(|hex| Rgba::from_hex(hex))
        .unwrap_or(Rgba([0.0, 0.0, 0.0, 1.0]))
}

/// The colors that the switcher mixes itself on its way.
pub fn switcher_colors(roles: &Roles) -> SwitcherColors {
    let role = |name: &str| rgba(role(roles, name));
    SwitcherColors {
        pill: role("surface-container-high"),
        field: role("primary-container"),
        panel: role("surface-container-low"),
    }
}

/// The whole style sheet: the app in the colors of the desktop, answers in those
/// of the wallpaper.
pub fn build_css(app: &Roles, palette: Option<&WallpaperPalette>, dark: bool) -> String {
    let mut css = String::with_capacity(32_768);
    css.push_str(":root {\n");
    let _ = writeln!(css, "  --hc-speed: {SPEED};");
    let mut app: Vec<_> = app.iter().collect();
    app.sort();
    for (name, color) in app {
        let _ = writeln!(css, "  --{name}: {color};");
    }
    // What waits for the reader, in every place that says so: a card, what stands
    // on it, and a sign on any other surface
    let violet = turn().needs_you.colors(dark);
    for (name, color) in [
        ("needs-you", violet.fill),
        ("on-needs-you", violet.ink),
        ("needs-you-mark", violet.mark),
        ("on-needs-you-mark", violet.mark_ink),
        ("needs-you-sign", violet.sign),
        ("on-needs-you-sign", violet.sign_ink),
    ] {
        let _ = writeln!(css, "  --{name}: {};", rgba(color));
    }

    let paper: HashMap<&'static str, String> =
        resolved_material_roles(palette, dark).into_iter().collect();
    for (token, role) in [
        ("on-surface", "on-surface"),
        ("on-surface-variant", "on-surface-variant"),
        ("primary", "primary"),
        ("on-primary", "on-primary"),
        ("error", "error"),
        ("surface-high", "surface-container-high"),
        ("outline", "outline-variant"),
    ] {
        if let Some(color) = paper.get(format!("--md-sys-color-{role}").as_str()) {
            let _ = writeln!(css, "  --md-{token}: {color};");
        }
    }
    let card = if dark { "#1C1B1A" } else { "#FFFCF0" };
    let _ = writeln!(css, "  --md-card: {card};");
    css.push_str("}\n\n");

    css.push_str(VIEWER_M3E_CSS);
    css.push('\n');
    css.push_str(markdown_reformed_gtk4::base_css());
    css
}

const VIEWER_M3E_CSS: &str = r#"
window.hc-window {
  background: var(--surface);
  color: var(--on-surface);
  /* The font of the desktop: a name such as "sans-serif" may be anything */
  font-family: initial;
}

/* ---- The pill, the tools and the lists ---- */
.hc-title-pill, .hc-round, .hc-row, .hc-button, .hc-answer, .hc-menu-row {
  border: none;
  box-shadow: none;
  background-image: none;
  text-shadow: none;
}
.hc-title-pill {
  min-height: 48px;
  padding: 0 10px 0 20px;
  border-radius: 24px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  transition: background-color calc(150ms / var(--hc-speed)) linear;
}
.hc-title-pill:hover { background: var(--surface-container-highest); }
.hc-ghost { padding: 0 10px 0 20px; min-height: 48px; color: var(--on-surface); }
.hc-pill-content sign { opacity: 0.7; margin-left: -4px; }
.hc-pill-title { font-size: 15px; font-weight: 500; margin-right: 10px; }
.hc-count {
  min-width: 10px;
  min-height: 24px;
  padding: 0 7px;
  margin-left: -4px;
  border-radius: 12px;
  background: var(--needs-you-sign);
  color: var(--on-needs-you-sign);
  font-size: 13px;
  font-weight: 700;
  font-feature-settings: "tnum";
}
.hc-round {
  min-width: 40px;
  min-height: 40px;
  padding: 0;
  border-radius: 20px;
  background: var(--surface);
  color: var(--on-surface-variant);
  transition: background-color calc(150ms / var(--hc-speed)) linear, border-radius calc(200ms / var(--hc-speed));
}
.hc-round:hover { background: var(--surface-container-high); color: var(--on-surface); }
.hc-round:active { border-radius: 12px; }
.hc-round.hc-on { background: var(--secondary-container); color: var(--on-secondary-container); }
.hc-menu > contents {
  padding: 8px;
  border-radius: 20px;
  border: none;
  background: var(--surface-container-high);
  color: var(--on-surface);
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.24);
  font-family: initial;
}
.hc-menu-row {
  min-height: 40px;
  padding: 0 14px;
  border-radius: 12px;
  background: transparent;
  color: var(--on-surface);
  font-size: 14px;
  font-weight: 500;
}
.hc-menu-row:hover { background: var(--surface-container-highest); }
.hc-key {
  padding: 2px 7px;
  border-radius: 7px;
  background: var(--surface-container-highest);
  color: var(--on-surface-variant);
  font-size: 12px;
  font-weight: 500;
}
.hc-switcher-field { padding: 0 28px 0 24px; color: var(--on-primary-container); }
.hc-switcher-field text { font-size: 20px; font-weight: 600; caret-color: var(--primary); }
.hc-switcher-field text > placeholder { color: alpha(var(--on-primary-container), 0.7); }
.hc-switcher-panel { padding: 12px; color: var(--on-surface); }
/* As round as the rows, or it cuts the outline of the first one */
.hc-switcher-rows { border-radius: 20px; }
.hc-search-field {
  min-height: 56px;
  padding: 0 24px 0 20px;
  margin-bottom: 12px;
  border-radius: 28px;
  background: var(--surface-container-high);
  color: var(--on-surface);
}
.hc-search-field sign { opacity: 0.7; }
.hc-search-field text { font-size: 16px; font-weight: 500; caret-color: var(--primary); }
.hc-search-field text > placeholder { color: var(--on-surface-variant); }
.hc-list-page { padding: 88px 24px 40px 24px; }
.hc-list-head {
  margin: 18px 16px 6px 16px;
  color: var(--on-surface-variant);
  font-size: 14px;
  font-weight: 500;
}
.hc-list-head:first-child { margin-top: 0; }
.hc-list-problem { margin: 4px 20px 12px 20px; color: var(--error); font-size: 14px; font-weight: 600; }
.hc-list-empty { padding: 48px 20px; color: var(--on-surface-variant); }
.hc-button {
  min-height: 40px;
  padding: 0 18px;
  border-radius: 20px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  font-size: 14px;
  font-weight: 500;
  transition: background-color calc(150ms / var(--hc-speed)) linear, border-radius calc(200ms / var(--hc-speed));
}
.hc-button:hover { background: var(--surface-container-highest); }
.hc-button:active { border-radius: 12px; }
.hc-row {
  min-height: 0;
  padding: 14px 16px;
  border-radius: 4px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  transition: background-color calc(150ms / var(--hc-speed)) linear, border-radius calc(200ms / var(--hc-speed)), box-shadow calc(120ms / var(--hc-speed)) linear;
}
.hc-row.hc-row-done { padding: 16px; background: var(--surface-container); }
.hc-row.hc-row-done .hc-row-line { margin-top: 4px; }
.hc-row:hover, .hc-row.hc-row-done:hover { background: var(--surface-container-highest); }
.hc-row:active { border-radius: 20px; }
.hc-row.hc-row-first { border-top-left-radius: 20px; border-top-right-radius: 20px; }
.hc-row.hc-row-last { border-bottom-left-radius: 20px; border-bottom-right-radius: 20px; }
.hc-row.hc-row-selected { border-radius: 20px; box-shadow: inset 0 0 0 2px var(--primary); }
/* More of them in less room, and the panel is as dark as what is done */
.hc-switcher-rows .hc-row:not(.hc-row-asks) { padding: 10px 16px; }
.hc-switcher-rows .hc-row.hc-row-done { background: var(--surface-container-high); }
.hc-switcher-rows .hc-row.hc-row-done:hover { background: var(--surface-container-highest); }
.hc-switcher-rows .hc-row.hc-row-done .hc-row-line { margin-top: 0; }
/* Of a question the outline, as its color says more */
.hc-row.hc-row-asks.hc-row-selected { box-shadow: inset 0 0 0 2px var(--on-needs-you); }
/* The switcher is there to choose, so the choice is as plain as it can be */
.hc-switcher-rows .hc-row.hc-row-selected:not(.hc-row-asks) {
  background: var(--primary);
  color: var(--on-primary);
  box-shadow: none;
}
.hc-switcher-rows .hc-row.hc-row-selected:not(.hc-row-asks) .hc-row-line,
.hc-switcher-rows .hc-row.hc-row-selected:not(.hc-row-asks) .hc-row-time { color: var(--on-primary); }
.hc-switcher-rows .hc-row.hc-row-selected .hc-mark-running { color: var(--on-primary); }
.hc-switcher-rows .hc-row.hc-row-selected .hc-mark-queued,
.hc-switcher-rows .hc-row.hc-row-selected .hc-unseen-dot { background: var(--on-primary); }
.hc-row-title { font-size: 16px; font-weight: 500; }
.hc-row-unseen .hc-row-title, .hc-row-asks .hc-row-title { font-weight: 700; }
.hc-row-line { font-size: 14px; font-weight: 400; color: var(--on-surface-variant); }
.hc-row-time {
  font-size: 12px;
  font-weight: 500;
  color: var(--on-surface-variant);
  font-feature-settings: "tnum";
}
.hc-row.hc-row-asks {
  margin-bottom: 6px;
  padding: 16px;
  border-radius: 32px;
  background: var(--needs-you);
  color: var(--on-needs-you);
}
.hc-row.hc-row-asks .hc-row-line { font-weight: 700; }
.hc-row.hc-row-asks .hc-row-line, .hc-row.hc-row-asks .hc-row-time { color: var(--on-needs-you); }
.hc-row-question, .hc-question-text {
  font-family: "Reforma 1969", "Reforma 2018", Georgia, serif;
  font-size: 25px;
  font-weight: 700;
  line-height: 1;
}
.hc-row-question.hc-long, .hc-question-text.hc-long { font-size: 20px; }
.hc-row-question { margin-top: 12px; }
.hc-row-answers { margin-top: 16px; }
.hc-row-answers:disabled { opacity: 0.5; }
.hc-answer {
  min-height: 48px;
  min-width: 72px;
  padding: 0 12px;
  border-radius: 24px;
  background: alpha(var(--on-needs-you), 0.12);
  color: var(--on-needs-you);
  font-size: 16px;
  font-weight: 700;
  transition: background-color calc(150ms / var(--hc-speed)) linear, border-radius calc(200ms / var(--hc-speed));
}
.hc-answer:hover { background: alpha(var(--on-needs-you), 0.2); }
.hc-answer:active, .hc-answer.hc-chosen { border-radius: 12px; }
.hc-answer.hc-yes { background: var(--needs-you-mark); color: var(--on-needs-you-mark); }
.hc-answer.hc-chosen { outline: 2px solid var(--on-needs-you); outline-offset: 2px; }
.hc-unseen-dot { min-width: 10px; min-height: 10px; border-radius: 5px; background: var(--primary); }
.hc-mark-question { color: var(--needs-you-mark); }
.hc-mark-question .hc-mark-sign { color: var(--on-needs-you-mark); font-size: 23px; font-weight: 800; }
.hc-mark-running { color: var(--primary); }
.hc-mark-queued { min-width: 14px; min-height: 14px; border-radius: 7px; background: var(--outline-variant); }
.hc-row-failed { color: var(--error); }
.hc-row-failed > label:first-child { font-weight: 800; }

/* ---- Small buttons ---- */
.hc-pill-btn {
  border-radius: 999px;
  padding: 6px 14px;
  min-height: 32px;
  min-width: 0;
  background: var(--surface-container-high);
  color: var(--on-surface);
  border: none;
  box-shadow: none;
  font-size: 13px;
  font-weight: 500;
  font-feature-settings: "tnum", "lnum";
  transition: background-color calc(140ms / var(--hc-speed)), color calc(140ms / var(--hc-speed)), border-radius calc(160ms / var(--hc-speed));
}
.hc-pill-btn:hover {
  background: var(--surface-container-highest);
}
.hc-pill-btn.hc-accent {
  background: var(--primary-container);
  color: var(--on-primary-container);
  font-weight: 600;
}
.hc-pill-btn.hc-primary-filled {
  background: var(--primary);
  color: var(--on-primary);
  font-weight: 600;
}
.hc-pill-btn.hc-danger {
  background: var(--error-container);
  color: var(--on-error-container);
  font-weight: 600;
}
.hc-pill-btn.hc-success {
  background: var(--success-container);
  color: var(--on-success-container);
  font-weight: 600;
}
/* ---- A conversation ---- */
/* 36 pixels from line to line. The factor is of the font's own height, which is tall */
.hc-column .md-p { line-height: 1.33; }
.hc-column .md-p-callout { line-height: 1.28; }
.hc-column { padding: 92px 24px 56px 24px; }
.hc-turn-card { margin-bottom: 24px; }
.hc-meta-text {
  font-size: 13px;
  font-weight: 400;
  font-feature-settings: "tnum";
  color: var(--on-surface-variant);
}
.hc-bubble {
  padding: 10px 16px;
  margin: 0 0 12px 80px;
  border-radius: 22px 22px 6px 22px;
  background: var(--surface-container-highest);
  color: var(--on-surface);
  font-size: 16px;
  line-height: 1.2;
}
.hc-waiting { margin-bottom: 12px; }
.hc-bubble.hc-waits {
  padding: 10px 16px 10px 12px;
  margin-bottom: 4px;
  background: transparent;
  box-shadow: inset 0 0 0 1px var(--outline-variant);
  color: var(--on-surface-variant);
}
.hc-bubble.hc-waits > sign { margin: 1px 8px 0 0; }
.hc-small-button {
  min-height: 40px;
  min-width: 0;
  padding: 0 16px;
  border: none;
  border-radius: 20px;
  background: transparent;
  color: var(--primary);
  box-shadow: none;
  font-size: 14px;
  font-weight: 500;
  transition: background-color calc(150ms / var(--hc-speed)) linear, border-radius calc(200ms / var(--hc-speed));
}
.hc-small-button:hover { background: alpha(var(--primary), 0.08); }
.hc-small-button:active { border-radius: 12px; }
.hc-small-button.hc-tonal { background: var(--secondary-container); color: var(--on-secondary-container); }
.hc-small-button.hc-tonal:hover { background: color-mix(in srgb, var(--secondary-container) 90%, var(--on-secondary-container)); }
.hc-turn-info {
  margin: 0 4px 12px 4px;
  font-size: 13px;
  font-feature-settings: "tnum";
  color: var(--on-surface-variant);
}
.hc-steps {
  margin-bottom: 12px;
  border-radius: 14px;
  background: var(--surface-container-highest);
  color: var(--on-surface-variant);
  font-size: 12px;
  transition: border-radius calc(200ms / var(--hc-speed));
}
.hc-steps.hc-open { border-radius: 20px; }
.hc-steps-pill {
  min-height: 28px;
  padding: 0 8px 0 12px;
  border: none;
  border-radius: 14px;
  background: none;
  color: inherit;
  box-shadow: none;
  font-size: 12px;
  font-weight: 500;
  transition: background-color calc(150ms / var(--hc-speed)) linear;
}
.hc-steps.hc-working .hc-steps-pill label { color: var(--primary); }
.hc-steps-pill:hover { background: alpha(var(--on-surface), 0.08); }
.hc-steps-clock { margin: 0 4px; font-feature-settings: "tnum"; }
.hc-steps-arrow { transition: transform calc(200ms / var(--hc-speed)); }
.hc-open .hc-steps-arrow { transform: rotate(180deg); }
.hc-steps-list { padding: 4px 12px 12px 12px; }
.hc-steps-list sign { margin-top: 2px; color: var(--tertiary); }
.hc-step-dot { min-width: 4px; min-height: 4px; margin: 6px 4px; border-radius: 2px; background: var(--primary); }
.hc-question-card {
  margin-bottom: 12px;
  padding: 12px;
  border-radius: 40px;
  background: var(--needs-you);
  color: var(--on-needs-you);
}
.hc-question-label { margin: 10px 12px 6px 12px; font-size: 14px; font-weight: 500; }
.hc-question-text { margin: 0 12px; }
.hc-question-answers { margin-top: 18px; }
.hc-answer.hc-answer-wide { min-height: 56px; border-radius: 28px; }
.hc-answer.hc-answer-wide:active { border-radius: 16px; }
.hc-answer-key {
  padding: 3px 8px;
  border-radius: 7px;
  background: alpha(currentColor, 0.16);
  font-size: 12px;
  font-weight: 500;
}
/* The sign stands where the text begins */
.hc-turn-foot { margin: 8px 0 0 -10px; }
.hc-turn-foot .hc-round { background: transparent; }
.hc-turn-foot .hc-round:hover { background: var(--surface-container-high); }
.hc-ending { margin-bottom: 12px; font-size: 16px; font-weight: 500; color: var(--on-surface-variant); }
.hc-problem {
  margin-bottom: 12px;
  padding: 12px;
  border-radius: 12px;
  background: var(--error-container);
  color: var(--on-error-container);
  font-size: 12px;
}

/* What scrolls out goes below the pill, and ends softly */
.hc-fade-top { min-height: 96px; background: linear-gradient(to bottom, var(--surface) 30%, alpha(var(--surface), 0)); }

.hc-remarkable-btn {
  padding: 3px 12px;
  min-height: 24px;
  border-radius: 999px;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
  border: none;
  font-family: initial;
  font-size: 13px;
  font-weight: 600;
  box-shadow: none;
}
.hc-remarkable-btn:hover { background: color-mix(in srgb, var(--secondary-container) 90%, var(--on-secondary-container)); }
.hc-remarkable-btn.hc-sent { background: var(--success-container); color: var(--on-success-container); }
.hc-remarkable-btn.hc-err { background: var(--error-container); color: var(--on-error-container); }

/* ---- Cards ----
   A card has no box around it. Its rows are blocks of one tone, and one thing in
   it is large */
.hc-card {
  margin: 20px 0;
  color: var(--on-surface);
  font-family: initial;
  font-size: 15px;
}
/* They go as far as the blocks above them */
.hc-card flowboxchild { padding: 0; }
.hc-card.hc-card-done { opacity: 0.85; }
.hc-card-head { padding: 0 4px; }
.hc-card-body { margin-top: 20px; }
.hc-card-title { font-size: 22px; font-weight: 500; color: var(--on-surface); }
.hc-card-subtitle { font-size: 14px; color: var(--on-surface-variant); }
.hc-card-section-head { padding: 0 4px; margin-top: 16px; }
.hc-card-section-title { font-size: 16px; font-weight: 700; color: var(--on-surface); }
.hc-card-item {
  padding: 14px 20px;
  border-radius: 20px;
  background: var(--surface-container);
  color: var(--on-surface);
}
.hc-card-rows > .hc-card-item { border-radius: 4px; }
.hc-card-rows > .hc-card-item:first-child { border-top-left-radius: 20px; border-top-right-radius: 20px; }
.hc-card-rows > .hc-card-item:last-child { border-bottom-left-radius: 20px; border-bottom-right-radius: 20px; }
.hc-card-item .hc-card-item { padding: 0; background: none; border-radius: 0; }
.hc-card-icon { min-width: 24px; color: var(--on-surface-variant); }
.hc-card-item-title { font-size: 16px; font-weight: 400; }
.hc-card-step .hc-card-item-title, .hc-card-item-title.hc-card-entry { font-weight: 600; }
.hc-card-when { font-size: 16px; font-weight: 600; font-feature-settings: "tnum", "lnum"; }
.hc-card-item-sub { font-size: 14px; color: var(--on-surface-variant); }
.hc-card-item-meta {
  font-size: 14px;
  font-weight: 500;
  font-feature-settings: "tnum", "lnum";
  color: var(--on-surface-variant);
}
.hc-card-portion { font-size: 16px; font-feature-settings: "tnum", "lnum"; min-width: 64px; }
/* Large numbers at the side, and text to be read from a distance */
.hc-card-rows > .hc-card-step { padding: 8px 4px; border-radius: 0; background: none; }
.hc-card-step .hc-card-item-sub { font-size: 16px; color: var(--on-surface); }
.hc-card-step-num {
  min-width: 27px;
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 34px;
  font-weight: 500;
  line-height: 0.8;
  font-feature-settings: "lnum";
  color: var(--primary);
}
.hc-card-more { min-height: 40px; }
.hc-card-badge { font-size: 14px; font-weight: 500; font-feature-settings: "tnum", "lnum"; color: var(--on-surface-variant); }
.hc-card-badge.hc-tone-accent, .hc-tone-accent-fg { color: var(--primary); }
.hc-card-badge.hc-tone-good, .hc-tone-good-fg { color: var(--success); }
.hc-card-badge.hc-tone-warn, .hc-tone-warn-fg { color: var(--secondary); }
.hc-card-badge.hc-tone-bad, .hc-tone-bad-fg { color: var(--error); }

.hc-card-text-lead { font-size: 16px; font-weight: 600; }
.hc-card-text-body { font-size: 16px; }
.hc-card-text-note { font-size: 14px; color: var(--on-surface-variant); }
.hc-card-text-note.hc-tone-bad-fg { color: var(--error); }
.hc-card-text-quote { font-size: 16px; padding: 0 0 0 12px; border-left: 3px solid alpha(var(--on-surface-variant), 0.4); }
.hc-card-code {
  padding: 14px 20px;
  border-radius: 20px;
  background: var(--surface-container);
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 13px;
}
.hc-card-divider { background: var(--outline-variant); min-height: 1px; margin: 4px; }

.hc-card-cover-hero { border-radius: 28px; background: var(--primary-container); min-height: 0; }
.hc-card-cover-hero.hc-cover-has-photo { min-height: 220px; }
.hc-card-cover-hero.hc-cover-bare { border-radius: 0; background: none; }
.hc-card-cover-scrim {
  padding: 22px 24px;
  background: linear-gradient(180deg, rgba(16, 15, 15, 0.42) 0%, rgba(16, 15, 15, 0.56) 55%, rgba(16, 15, 15, 0.78) 100%);
}
.hc-card-cover-plain { padding: 22px 24px; color: var(--on-primary-container); }
.hc-cover-bare .hc-card-cover-plain { padding: 0 4px; color: var(--on-surface); }
.hc-card-cover-plain .hc-card-text-note { color: inherit; opacity: 0.82; }
.hc-card-cover-on-photo, .hc-card-cover-on-photo label {
  color: #FFFCF0;
  text-shadow: 0 1px 4px rgba(0, 0, 0, 0.45);
}
.hc-card-cover-over { font-size: 16px; font-weight: 700; }
.hc-card-cover-figure, .hc-card-cover-name { font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif; }
.hc-card-cover-figure { font-size: 80px; font-weight: 400; line-height: 0.8; font-feature-settings: "tnum", "lnum"; }
.hc-card-cover-name { font-size: 48px; font-weight: 700; line-height: 0.85; }
.hc-cover-bare .hc-card-cover-name { color: var(--primary); }
.hc-card-cover-title { font-size: 22px; font-weight: 700; }
.hc-card-cover-figures { padding: 16px 4px 4px 4px; }
.hc-card-fig-val { font-size: 16px; font-weight: 700; font-feature-settings: "tnum", "lnum"; }
.hc-card-fig-lbl { font-size: 14px; color: var(--on-surface-variant); }

.hc-pill-btn.hc-card-button {
  min-height: 40px;
  padding: 0 18px;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
  font-size: 14px;
  font-weight: 500;
}
.hc-card-button:hover { background: color-mix(in srgb, var(--secondary-container) 90%, var(--on-secondary-container)); }
.hc-pill-btn.hc-card-button.hc-link { background: transparent; color: var(--primary); }
/* It begins where the text above it does */
.hc-card-body > .hc-link, .hc-card flowboxchild:first-child > .hc-link { margin-left: -14px; }
.hc-pill-btn.hc-card-button.hc-link:hover { background: alpha(var(--primary), 0.08); }
.hc-pill-btn.hc-card-button:active { border-radius: 12px; }
.hc-pill-btn.hc-card-button.hc-primary-filled { background: var(--primary); color: var(--on-primary); }
.hc-pill-btn.hc-card-button.hc-danger { background: var(--error-container); color: var(--on-error-container); }
.hc-pill-btn.hc-card-button.hc-success { background: var(--success-container); color: var(--on-success-container); }
.hc-card-choice-btn, .hc-card-stepper-btn, .hc-card-stepper-value {
  min-height: 40px;
  min-width: 0;
  padding: 0 10px;
  border: none;
  border-radius: 6px;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
  box-shadow: none;
  font-size: 14px;
  font-weight: 500;
  font-feature-settings: "tnum";
  transition: background-color calc(150ms / var(--hc-speed)) linear, border-radius calc(200ms / var(--hc-speed));
}
.hc-card-stepper-btn { min-width: 20px; font-size: 18px; }
.hc-card-stepper-value { padding: 0 14px; font-weight: 700; }
.hc-card-choice-btn:first-child, .hc-card-stepper-btn:first-child { border-top-left-radius: 20px; border-bottom-left-radius: 20px; }
.hc-card-choice-btn:last-child, .hc-card-stepper-btn:last-child { border-top-right-radius: 20px; border-bottom-right-radius: 20px; }
.hc-card-choice-btn.hc-chosen { border-radius: 20px; background: var(--primary); color: var(--on-primary); }
.hc-card-avatar {
  min-width: 32px;
  min-height: 32px;
  border-radius: 16px;
  font-size: 12px;
  font-weight: 700;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
}
.hc-card-avatar.hc-ans-yes { background: var(--success-container); color: var(--on-success-container); }
.hc-card-avatar.hc-ans-no { background: var(--error-container); color: var(--on-error-container); }
.hc-card-avatar.hc-ans-maybe { background: var(--primary-container); color: var(--on-primary-container); }

/* ---- The composer ---- */
/* Around it the pointer gets to the text behind */
.hc-composer-wrap { margin: 0 24px 24px 24px; }
/* As high above the window as the one of Android, 6 dp */
.hc-composer > wavebar {
  border-radius: 40px;
  box-shadow: 0 3px 5px -1px rgba(0, 0, 0, 0.14), 0 6px 14px rgba(0, 0, 0, 0.16);
}
/* Its body is painted by the wave */
.hc-composer-row {
  min-height: 48px;
  padding: 16px 16px 16px 24px;
  color: var(--on-surface);
}
.hc-composer-text { margin-right: 16px; }
.hc-composer-input, .hc-composer-input text {
  background: transparent;
  color: var(--on-surface);
  caret-color: var(--primary);
  font-size: 18px;
}
.hc-composer-hint { font-size: 18px; color: var(--on-surface-variant); }
.hc-profile {
  min-height: 32px;
  min-width: 32px;
  padding: 0 14px;
  margin: 8px 12px 8px -12px;
  border: none;
  border-radius: 16px;
  background: alpha(var(--on-surface), 0.09);
  color: var(--on-surface-variant);
  box-shadow: none;
  font-size: 14px;
  font-weight: 500;
  transition: background-color calc(150ms / var(--hc-speed)) linear, color calc(150ms / var(--hc-speed)) linear;
}
.hc-profile:hover { color: var(--on-surface); }
.hc-profile.hc-chosen { background: var(--secondary-container); color: var(--on-secondary-container); }
.hc-act {
  min-width: 0;
  min-height: 0;
  padding: 0;
  border: none;
  background: none;
  box-shadow: none;
  transition: opacity calc(150ms / var(--hc-speed)) linear;
}
.hc-act blob { color: var(--primary); transition: color calc(150ms / var(--hc-speed)) linear; }
.hc-act sign { color: var(--on-primary); }
.hc-act > overlay { transition: transform calc(200ms / var(--hc-speed)) cubic-bezier(0.3, 1.5, 0.6, 1); }
.hc-act:active > overlay { transform: scale(0.86); }
.hc-act:disabled { opacity: 0.38; }
/* The bar of the overlay has the color that a stop has here */
.hc-composer .hc-act.hc-stops blob { color: var(--primary-container); }
.hc-composer .hc-act.hc-stops sign { color: var(--on-primary-container); }
.hc-composer .hc-act:disabled { opacity: 1; }
.hc-composer .hc-act:disabled blob { color: alpha(var(--on-surface), 0.1); }
.hc-composer .hc-act:disabled sign { color: alpha(var(--on-surface), 0.38); }
/* Beside the face, which looks over the edge below it */
.hc-changes-chip {
  margin: 0 0 8px 112px;
  border-radius: 18px;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
}
.hc-changes-text, .hc-changes-clear {
  min-height: 36px;
  min-width: 0;
  padding: 0 8px 0 16px;
  border: none;
  border-radius: 18px;
  background: none;
  color: inherit;
  box-shadow: none;
  font-size: 14px;
  font-weight: 600;
}
.hc-changes-clear { padding: 0 12px 0 8px; }
.hc-changes-lines { padding: 0 16px 12px 16px; font-size: 14px; }

/* ---- Behind a dialog ---- */
.hc-scrim {
  background: rgba(16, 15, 15, 0.42);
}

/* ---- Floating Find Pill, Popovers, Modals, Snackbars ---- */
.hc-find-pill {
  min-height: 40px;
  padding: 4px 4px 4px 18px;
  margin: 76px 24px 12px 24px;
  border-radius: 24px;
  background: var(--surface-container-highest);
  color: var(--on-surface);
  box-shadow: 0 6px 20px alpha(black, 0.16);
}
.hc-find-pill entry,
.hc-card-item entry {
  background: none;
  color: var(--on-surface);
  caret-color: var(--primary);
  border: none;
  outline: none;
  padding: 0;
  min-height: 40px;
  box-shadow: none;
  font-size: 16px;
}
.hc-find-pill .hc-round { background: transparent; margin-left: -8px; }
.hc-find-pill .hc-round:hover { background: alpha(var(--on-surface), 0.08); }
.hc-prev { transform: rotate(180deg); }
.hc-card-item entry {
  padding: 0 16px;
  border-radius: 20px;
  background: var(--surface-container-highest);
}
.hc-find-pill entry selection,
.hc-card-item entry selection,
.hc-composer-input selection,
label selection {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-modal-card .hc-round { background: transparent; margin: -8px -8px 0 0; }
.hc-modal-card .hc-round:hover { background: alpha(var(--on-surface), 0.08); }
.hc-keycap { font-size: 14px; font-weight: 600; }
.hc-modal-card {
  padding: 20px 24px;
  border-radius: 28px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  box-shadow: 0 12px 40px rgba(0, 0, 0, 0.24);
}
.hc-toast {
  padding: 10px 16px;
  margin-bottom: 8px;
  border-radius: 20px;
  background: var(--inverse-surface);
  color: var(--inverse-on-surface);
  font-size: 13.5px;
  font-weight: 500;
  box-shadow: 0 6px 20px rgba(0, 0, 0, 0.28);
}
.hc-toast-btn {
  padding: 4px 10px;
  min-height: 24px;
  border-radius: 999px;
  background: alpha(var(--inverse-on-surface), 0.14);
  color: var(--inverse-primary);
  font-size: 12px;
  font-weight: 600;
  border: none;
  box-shadow: none;
}
.hc-plain-text {
  padding: 10px;
  border-radius: 16px;
  background: var(--surface-container-lowest);
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 12.5px;
}

/* ---- GTK Controls (its own theme paints them light and blue) ---- */
switch, scale > trough, checkbutton, dropdown > button {
  outline-color: var(--primary);
}
switch {
  background: var(--surface-container-highest);
  border-color: var(--outline);
}
switch > slider {
  background: var(--outline);
  border-color: var(--outline);
  box-shadow: none;
}
switch:checked {
  background: var(--primary);
  border-color: var(--primary);
}
switch:checked > slider {
  background: var(--on-primary);
  border-color: var(--primary);
}
scale > trough, progressbar > trough {
  background: var(--outline-variant);
  border-color: var(--outline-variant);
}
scale > trough > highlight, progressbar > trough > progress {
  background: var(--primary);
  border-color: var(--primary);
}
progressbar > trough.empty > progress {
  background: none;
  border-color: transparent;
}
scale > trough > slider {
  background: var(--primary);
  border-color: var(--primary);
  box-shadow: none;
}
/* In a card: a thick bar with a gap around its handle */
.hc-card scale > trough { min-height: 14px; border-radius: 7px; background: var(--secondary-container); border: none; }
.hc-card scale > trough > highlight { min-height: 14px; border-radius: 7px; }
.hc-card scale > trough > slider {
  min-width: 4px;
  min-height: 36px;
  margin: -11px 0;
  border-radius: 2px;
  box-shadow: 0 0 0 5px var(--surface-container);
}
check, radio {
  background: transparent;
  border-color: var(--on-surface-variant);
  color: var(--on-primary);
  box-shadow: none;
}
check:checked, radio:checked {
  background: var(--primary);
  border-color: var(--primary);
}
dropdown > button {
  border-radius: 999px;
  padding: 6px 14px;
  min-height: 32px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  border: none;
  box-shadow: none;
  font-size: 13px;
  font-weight: 500;
}
dropdown > button:hover, dropdown > button:checked {
  background: var(--surface-container-highest);
}
dropdown > popover > contents {
  background: var(--surface-container-high);
  color: var(--on-surface);
  border: 1px solid var(--outline-variant);
  border-radius: 16px;
  font-family: initial;
  font-size: 13px;
}
dropdown > popover listview {
  background: transparent;
  color: var(--on-surface);
}
dropdown > popover listview > row {
  color: var(--on-surface);
  border-radius: 10px;
}
dropdown > popover listview > row:hover {
  background: var(--surface-container-highest);
}
dropdown > popover listview > row:selected {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
switch:disabled, scale:disabled, checkbutton:disabled, dropdown:disabled {
  opacity: 0.5;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer_core::palette::parse_palette_json;

    #[test]
    fn build_css_populates_m3_roles_for_light_dark_and_custom_wallpaper() {
        let wp = parse_palette_json(r##"{"primary_hex":"#3b82f6"}"##).expect("palette");
        let light = build_css(&app_roles(None, Some(&wp), false), Some(&wp), false);
        let dark = build_css(&app_roles(None, Some(&wp), true), Some(&wp), true);
        assert!(light.contains("  --primary: #"));
        assert!(light.contains("--md-on-surface: #"));
        assert!(light.contains(".md-code-block"));
        assert!(
            !light.contains("light-dark("),
            "GTK4 CSS must resolve light-dark()"
        );
        assert!(
            !dark.contains("light-dark("),
            "GTK4 CSS must resolve light-dark()"
        );
    }

    const DESKTOP: &str = r##"{
        "light": {"surface": "#f0f0f0", "primary": "#112233"},
        "dark": {"surface": "#101010", "primary": "#aabbcc", "x": "red; } * {"}
    }"##;

    #[test]
    fn the_app_has_the_colors_of_the_desktop_and_answers_keep_theirs() {
        let wallpaper = parse_palette_json(r##"{"primary_hex":"#3b82f6"}"##).unwrap();
        let desktop = DesktopTheme::parse(DESKTOP).unwrap();
        for (dark, primary) in [(false, "#112233"), (true, "#aabbcc")] {
            let roles = app_roles(Some(&desktop), Some(&wallpaper), dark);
            assert_eq!(roles["primary"], primary);
            assert!(
                roles.contains_key("success"),
                "the desktop has no such role"
            );
            let css = build_css(&roles, Some(&wallpaper), dark);
            assert!(css.contains(&format!("  --primary: {primary};")));
            assert!(!css.contains(&format!("--md-primary: {primary};")));
            assert!(!css.contains("red; }"), "only colors come in");
        }
    }

    #[test]
    fn the_window_has_the_background_of_the_terminal_and_a_panel_has_not() {
        let plain = DesktopTheme::parse(DESKTOP).unwrap();
        let with = DESKTOP.trim_end().trim_end_matches('}');
        let desktop = DesktopTheme::parse(&format!(
            r##"{with}, "window": {{"dark": {{"surface": "#000001", "x": "red"}}}}}}"##
        ))
        .unwrap();
        let surface = |roles: Roles| roles["surface"].clone();
        assert_eq!(surface(app_roles(Some(&desktop), None, true)), "#101010");
        let roles = window_roles(Some(&desktop), None, true);
        assert_eq!(roles["primary"], "#aabbcc");
        assert!(!roles.contains_key("x"), "only colors come in");
        assert_eq!(surface(roles), "#000001");
        assert_eq!(
            surface(window_roles(Some(&desktop), None, false)),
            "#f0f0f0"
        );
        assert_eq!(surface(window_roles(Some(&plain), None, true)), "#101010");
    }

    #[test]
    fn what_is_no_theme_is_none() {
        for raw in [
            "",
            "[]",
            "{}",
            r#"{"light": {}, "dark": {}}"#,
            r#"{"light": 1}"#,
        ] {
            assert_eq!(DesktopTheme::parse(raw), None, "{raw}");
        }
    }

    #[test]
    fn new_wallpaper_replaces_material_roles_cleanly() {
        let a = parse_palette_json(r##"{"primary_hex":"#2f7d32"}"##).unwrap();
        let b = parse_palette_json(r##"{"primary_hex":"#1d4ed8"}"##).unwrap();
        let pa = markdown_palette(Some(&a), false);
        let pb = markdown_palette(Some(&b), false);
        assert_ne!(pa.primary, pb.primary);
        assert_eq!(
            pa.error, pb.error,
            "error color stays fixed across wallpapers"
        );
    }

    #[test]
    fn gtk_controls_take_their_colors_from_the_palette() {
        for dark in [false, true] {
            let css = build_css(&app_roles(None, None, dark), None, dark);
            let block = |selector: &str| {
                let start = css
                    .find(&format!("\n{selector} {{"))
                    .unwrap_or_else(|| panic!("no rule for `{selector}`"));
                css[start..].split('}').next().unwrap_or_default()
            };
            for selector in [
                "switch:checked",
                "scale > trough > highlight, progressbar > trough > progress",
                "check:checked, radio:checked",
            ] {
                assert!(block(selector).contains("background: var(--primary);"));
            }
            for selector in ["dropdown > button", "dropdown > popover > contents"] {
                assert!(block(selector).contains("background: var(--surface-container-high);"));
            }
        }
    }
}
