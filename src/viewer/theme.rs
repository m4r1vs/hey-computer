//! Material Design 3 Expressive GTK4 theme engine for `hey-computer-viewer`.
//!
//! The app has the colors of the desktop ([`DesktopTheme`]) and its font, so that
//! it looks like the shell around it. Answers, rendered by
//! `markdown-reformed-gtk4`, have the warm paper and the ink of
//! [`hey_computer::viewer_core::palette`], which is also what the app falls back
//! to without a theme of the desktop.

use std::collections::HashMap;
use std::fmt::Write as _;

use gtk4::gdk;
use hey_computer::viewer_core::palette::{WallpaperPalette, resolved_material_roles};
use markdown_reformed_gtk4::Palette as MarkdownPalette;

use super::nav::SwitcherColors;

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
}

impl DesktopTheme {
    /// `None` if it is no theme. What is no color is left out, as it would go
    /// into the style sheet.
    pub fn parse(raw: &str) -> Option<Self> {
        let mut theme: Self = serde_json::from_str(raw).ok()?;
        for roles in [&mut theme.light, &mut theme.dark] {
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
    roles
}

/// The colors that the switcher mixes itself on its way.
pub fn switcher_colors(roles: &Roles) -> SwitcherColors {
    let role = |name: &str| {
        roles
            .get(name)
            .and_then(|hex| gdk::RGBA::parse(hex.as_str()).ok())
            .unwrap_or(gdk::RGBA::BLACK)
    };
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
    let mut app: Vec<_> = app.iter().collect();
    app.sort();
    for (name, color) in app {
        let _ = writeln!(css, "  --{name}: {color};");
    }
    // What waits for the reader, in every place that says so
    css.push_str("  --needs-you: var(--primary-container);\n");
    css.push_str("  --on-needs-you: var(--on-primary-container);\n");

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
  transition: background-color 150ms linear;
}
.hc-title-pill:hover { background: var(--surface-container-highest); }
.hc-ghost { padding: 0 10px 0 20px; min-height: 48px; color: var(--on-surface); }
.hc-pill-content sign { opacity: 0.7; margin-left: -4px; }
.hc-pill-title { font-size: 15px; font-weight: 600; margin-right: 10px; }
.hc-count {
  min-width: 10px;
  min-height: 24px;
  padding: 0 7px;
  margin-left: -4px;
  border-radius: 12px;
  background: var(--needs-you);
  color: var(--on-needs-you);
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
  transition: background-color 150ms linear, border-radius 200ms;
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
.hc-switcher-rows { border-radius: 26px; }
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
  min-height: 40px;
  margin-top: 8px;
  padding: 0 20px;
  color: var(--on-surface-variant);
  font-size: 14px;
  font-weight: 600;
}
.hc-list-empty { padding: 48px 20px; color: var(--on-surface-variant); }
.hc-button {
  min-height: 40px;
  padding: 0 18px;
  border-radius: 20px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  font-size: 14px;
  font-weight: 600;
  transition: background-color 150ms linear, border-radius 200ms;
}
.hc-button:hover { background: var(--surface-container-highest); }
.hc-button:active { border-radius: 12px; }
.hc-row {
  min-height: 64px;
  padding: 0 20px;
  border-radius: 6px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  transition: background-color 150ms linear, border-radius 200ms, box-shadow 120ms linear;
}
.hc-row:hover { background: var(--surface-container-highest); }
.hc-row:active { border-radius: 20px; }
.hc-row.hc-row-first { border-top-left-radius: 20px; border-top-right-radius: 20px; }
.hc-row.hc-row-last { border-bottom-left-radius: 20px; border-bottom-right-radius: 20px; }
.hc-row.hc-row-selected { border-radius: 20px; box-shadow: inset 0 0 0 2px var(--primary); }
.hc-row-title { font-size: 15px; font-weight: 600; }
.hc-row-line { font-size: 13px; font-weight: 400; color: var(--on-surface-variant); }
.hc-row-time {
  font-size: 13px;
  font-weight: 400;
  color: var(--on-surface-variant);
  font-feature-settings: "tnum";
}
.hc-row.hc-row-asks {
  padding: 14px 20px 18px 20px;
  background: var(--needs-you);
  color: var(--on-needs-you);
}
.hc-row.hc-row-asks .hc-row-line, .hc-row.hc-row-asks .hc-row-time { color: var(--on-needs-you); opacity: 0.8; }
.hc-row-question { font-family: "Reforma 1969", "Reforma 2018", Georgia, serif; font-size: 21px; font-weight: 500; line-height: 1; margin: 10px 0 0 50px; }
.hc-row-answers { margin: 14px 0 0 50px; }
.hc-answer {
  min-height: 40px;
  min-width: 72px;
  padding: 0 20px;
  border-radius: 20px;
  background: alpha(var(--on-needs-you), 0.12);
  color: var(--on-needs-you);
  font-size: 14px;
  font-weight: 600;
  transition: background-color 150ms linear, border-radius 200ms;
}
.hc-answer:hover { background: alpha(var(--on-needs-you), 0.2); }
.hc-answer:active, .hc-answer.hc-chosen { border-radius: 12px; }
.hc-answer.hc-yes { background: var(--on-needs-you); color: var(--needs-you); }
.hc-answer.hc-chosen { box-shadow: 0 0 0 2px var(--needs-you), 0 0 0 4px var(--on-needs-you); }
.hc-unseen-dot { min-width: 10px; min-height: 10px; border-radius: 5px; background: var(--primary); }
.hc-mark-question { color: var(--on-needs-you); }
.hc-mark-question .hc-mark-sign { color: var(--needs-you); font-size: 17px; font-weight: 800; }
.hc-mark-running { color: var(--primary); }
.hc-mark-failed { color: var(--error); }
.hc-mark-failed .hc-mark-sign { color: var(--on-error); font-size: 13px; font-weight: 800; }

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
  transition: background-color 140ms, color 140ms, border-radius 160ms;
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
.hc-turn-card { margin-bottom: 36px; }
.hc-meta-text {
  font-size: 13px;
  font-weight: 400;
  font-feature-settings: "tnum";
  color: var(--on-surface-variant);
}
.hc-bubble {
  padding: 11px 18px;
  margin: 0 0 20px 80px;
  border-radius: 22px 22px 6px 22px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  font-size: 16px;
  line-height: 1.2;
}
.hc-bubble.hc-waits {
  padding: 6px 6px 6px 18px;
  margin-bottom: 8px;
  border-radius: 24px 24px 6px 24px;
  background: transparent;
  box-shadow: inset 0 0 0 1px var(--outline-variant);
  color: var(--on-surface-variant);
}
.hc-bubble.hc-waits > label { margin: 5px 12px 5px 0; }
.hc-small-button {
  min-height: 34px;
  min-width: 0;
  padding: 0 14px;
  border: none;
  border-radius: 17px;
  background: transparent;
  color: var(--on-surface-variant);
  box-shadow: none;
  font-size: 13px;
  font-weight: 600;
  transition: background-color 150ms linear, border-radius 200ms;
}
.hc-small-button:hover { background: alpha(var(--on-surface), 0.08); }
.hc-small-button:active { border-radius: 10px; }
.hc-small-button.hc-tonal { background: var(--secondary-container); color: var(--on-secondary-container); }
.hc-small-button.hc-tonal:hover { background: color-mix(in srgb, var(--secondary-container) 90%, var(--on-secondary-container)); }
.hc-turn-info {
  margin: 0 4px 12px 4px;
  font-size: 13px;
  font-feature-settings: "tnum";
  color: var(--on-surface-variant);
}
.hc-steps { margin-bottom: 14px; }
.hc-steps-pill {
  min-height: 32px;
  padding: 0 14px;
  border: none;
  border-radius: 16px;
  background: var(--surface-container-high);
  color: var(--on-surface-variant);
  box-shadow: none;
  font-size: 13px;
  font-weight: 500;
  transition: background-color 150ms linear, border-radius 200ms;
}
.hc-steps-pill:hover { background: var(--surface-container-highest); }
.hc-steps-pill:active { border-radius: 10px; }
.hc-steps-clock { font-feature-settings: "tnum"; }
.hc-steps-arrow { margin-right: -4px; transition: transform 200ms; }
.hc-open .hc-steps-arrow { transform: rotate(180deg); }
.hc-steps-list { padding: 12px 14px 4px 14px; font-size: 14px; color: var(--on-surface-variant); }
.hc-answered {
  min-height: 48px;
  margin-bottom: 14px;
  padding: 0 20px 0 12px;
  border-radius: 24px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  font-size: 15px;
  font-weight: 600;
}
.hc-answered-tick {
  min-width: 28px;
  min-height: 28px;
  border-radius: 14px;
  background: var(--primary);
  color: var(--on-primary);
}
.hc-question-card {
  margin-bottom: 16px;
  padding: 24px;
  border-radius: 40px;
  background: var(--needs-you);
  color: var(--on-needs-you);
}
.hc-question-label { margin: 0 4px 8px 4px; font-size: 13px; font-weight: 600; opacity: 0.8; }
.hc-question-text {
  margin: 0 4px;
  font-family: "Reforma 1969", "Reforma 2018", Georgia, serif;
  font-size: 25px;
  font-weight: 700;
  line-height: 1;
}
.hc-question-answers { margin-top: 20px; }
.hc-answer.hc-answer-wide { min-height: 56px; border-radius: 28px; font-size: 16px; }
.hc-answer.hc-answer-wide:active { border-radius: 16px; }
.hc-answer-key {
  padding: 3px 8px;
  border-radius: 7px;
  background: alpha(currentColor, 0.16);
  font-size: 12px;
  font-weight: 500;
}
.hc-turn-foot { margin: 6px 0 0 4px; }
.hc-turn-foot .hc-round { background: transparent; }
.hc-turn-foot .hc-round:hover { background: var(--surface-container-high); }
.hc-status-banner {
  margin-top: 8px;
  padding: 14px 20px;
  border-radius: 20px;
  background: var(--surface-container-high);
  color: var(--on-surface);
}
.hc-status-banner.hc-error { background: var(--error-container); color: var(--on-error-container); }
.hc-banner-title { font-size: 15px; font-weight: 600; }
.hc-banner-detail { font-size: 14px; }

/* What scrolls out goes below the pill and the composer, and ends softly */
.hc-fade-top { min-height: 96px; background: linear-gradient(to bottom, var(--surface) 30%, alpha(var(--surface), 0)); }
.hc-fade-bottom { min-height: 40px; background: linear-gradient(to top, var(--surface), alpha(var(--surface), 0)); }

.hc-remarkable-btn {
  padding: 3px 10px;
  min-height: 24px;
  border-radius: 999px;
  background: var(--surface-container-high);
  color: var(--primary);
  border: 1px solid alpha(var(--primary), 0.3);
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 11px;
  font-weight: 600;
  box-shadow: none;
}
.hc-remarkable-btn:hover {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-remarkable-btn.hc-sent {
  background: var(--success-container);
  color: var(--on-success-container);
  border-color: transparent;
}
.hc-remarkable-btn.hc-err {
  background: var(--error-container);
  color: var(--on-error-container);
  border-color: transparent;
}

/* ---- Material 3 Expressive Widget Cards (always opaque for WCAG contrast) ---- */
.hc-card {
  margin: 16px 0;
  border-radius: 24px;
  background: var(--surface-container-low);
  color: var(--on-surface);
  border: 1px solid var(--outline-variant);
  box-shadow: 0 2px 12px rgba(0, 0, 0, 0.08);
}
.hc-card.hc-card-done {
  opacity: 0.92;
}
.hc-card-head {
  padding: 18px 20px 10px 20px;
}
.hc-card-title {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 24px;
  font-weight: 500;
  color: var(--on-surface);
}
.hc-card-subtitle {
  font-size: 13px;
  color: var(--on-surface-variant);
  margin-top: 2px;
}
.hc-card-body {
  padding: 10px 20px 18px 20px;
}
.hc-card-section-title {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.06em;
  color: var(--on-surface-variant);
  margin-top: 10px;
  margin-bottom: 6px;
}
.hc-card-item {
  padding: 10px 14px;
  border-radius: 14px;
  background: var(--surface-container);
  color: var(--on-surface);
}
.hc-card-item-title {
  font-size: 14.5px;
  font-weight: 500;
  color: var(--on-surface);
}
.hc-card-item-sub {
  font-size: 12.5px;
  color: var(--on-surface-variant);
}
.hc-card-item-meta {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 12px;
  font-weight: 500;
  font-feature-settings: "tnum", "lnum";
  color: var(--on-surface-variant);
}
.hc-card-portion {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 12.5px;
  font-weight: 700;
  font-feature-settings: "tnum", "lnum";
  color: var(--primary);
  min-width: 64px;
}
.hc-card-step-num {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 12px;
  font-weight: 700;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-card-badge {
  padding: 3px 10px;
  border-radius: 999px;
  font-size: 11.5px;
  font-weight: 600;
  font-feature-settings: "tnum", "lnum";
  background: var(--surface-container-high);
  color: var(--on-surface-variant);
}
.hc-card-badge.hc-tone-accent {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-card-badge.hc-tone-good {
  background: var(--success-container);
  color: var(--on-success-container);
}
.hc-card-badge.hc-tone-warn {
  background: var(--secondary-container);
  color: var(--on-secondary-container);
}
.hc-card-badge.hc-tone-bad {
  background: var(--error-container);
  color: var(--on-error-container);
}
.hc-tone-accent-fg { color: var(--primary); }
.hc-tone-good-fg { color: var(--success); }
.hc-tone-warn-fg { color: var(--secondary); }
.hc-tone-bad-fg { color: var(--error); }

.hc-card-text-lead {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 20px;
  font-weight: 500;
  line-height: 1.4;
}
.hc-card-text-body {
  font-size: 14.5px;
  line-height: 1.5;
}
.hc-card-text-note {
  font-size: 12.5px;
  color: var(--on-surface-variant);
}
.hc-card-text-quote {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-style: italic;
  font-size: 16px;
  padding: 8px 14px;
  border-left: 3px solid var(--primary);
  background: var(--surface-container);
  border-radius: 0 12px 12px 0;
}
.hc-card-code {
  padding: 10px 14px;
  border-radius: 14px;
  background: var(--surface-container-lowest);
  border: 1px solid var(--outline-variant);
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 12.5px;
  line-height: 1.55;
}
.hc-card-divider {
  background: var(--outline-variant);
  min-height: 1px;
  margin: 8px 0;
}
.hc-card-cover-hero {
  border-radius: 23px 23px 0 0;
  background: var(--primary-container);
  min-height: 0;
}
.hc-card-cover-hero.hc-cover-has-photo {
  min-height: 196px;
}
.hc-card-cover-scrim {
  padding: 20px 22px 20px 22px;
  background: linear-gradient(180deg, rgba(16, 15, 15, 0.42) 0%, rgba(16, 15, 15, 0.56) 55%, rgba(16, 15, 15, 0.78) 100%);
}
.hc-card-cover-plain {
  padding: 18px 22px 18px 22px;
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-card-cover-plain .hc-card-text-note {
  color: var(--on-primary-container);
  opacity: 0.82;
}
.hc-card-cover-on-photo,
.hc-card-cover-on-photo label {
  color: #FFFCF0;
  text-shadow: 0 1px 4px rgba(0, 0, 0, 0.45);
}
.hc-card-cover-over {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.06em;
  opacity: 0.85;
}
.hc-card-cover-figure {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 48px;
  font-weight: 400;
  line-height: 1.05;
  font-feature-settings: "tnum", "lnum";
}
.hc-card-cover-title {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 24px;
  font-weight: 500;
}
.hc-card-cover-figures {
  padding: 12px 20px;
  background: var(--surface-container);
  border-bottom: 1px solid var(--outline-variant);
}
.hc-card-fig-val {
  font-size: 16px;
  font-weight: 700;
  font-feature-settings: "tnum", "lnum";
  color: var(--on-surface);
}
.hc-card-fig-lbl {
  font-size: 11px;
  color: var(--on-surface-variant);
}
.hc-card-stepper {
  padding: 6px 10px;
  border-radius: 999px;
  background: var(--surface-container-high);
}
.hc-card-stepper-btn {
  min-width: 30px;
  min-height: 30px;
  padding: 0;
  border-radius: 999px;
  background: var(--primary-container);
  color: var(--on-primary-container);
  font-weight: 700;
  border: none;
  box-shadow: none;
}
.hc-card-choice-btn {
  padding: 5px 12px;
  border-radius: 999px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  border: 1px solid var(--outline-variant);
  font-size: 12.5px;
  box-shadow: none;
}
.hc-card-choice-btn.hc-chosen {
  background: var(--primary);
  color: var(--on-primary);
  border-color: var(--primary);
  font-weight: 600;
}
.hc-card-avatar {
  min-width: 26px;
  min-height: 26px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 700;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
}
.hc-card-avatar.hc-ans-yes { background: var(--success-container); color: var(--on-success-container); }
.hc-card-avatar.hc-ans-no { background: var(--error-container); color: var(--on-error-container); }
.hc-card-avatar.hc-ans-maybe { background: var(--primary-container); color: var(--on-primary-container); }

/* ---- The composer ---- */
.hc-composer-wrap { padding: 0 24px 24px 24px; }
.hc-composer {
  min-height: 48px;
  padding: 16px 16px 16px 28px;
  border-radius: 40px;
  background: var(--surface-container-highest);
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
  transition: background-color 150ms linear, color 150ms linear;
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
  transition: opacity 150ms linear;
}
.hc-act blob { color: var(--primary); transition: color 150ms linear; }
.hc-act sign { color: var(--on-primary); }
.hc-act.hc-hears blob { color: var(--tertiary-container); }
.hc-act.hc-hears sign { color: var(--on-tertiary-container); }
.hc-act > overlay { transition: transform 200ms cubic-bezier(0.3, 1.5, 0.6, 1); }
.hc-act:active > overlay { transform: scale(0.92); }
.hc-act:disabled { opacity: 0.38; }
.hc-changes-chip {
  margin: 0 0 8px 12px;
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
  padding: 6px 12px;
  margin: 72px 18px 12px 18px;
  border-radius: 999px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  border: 1.5px solid var(--primary);
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.20);
}
.hc-find-pill entry,
.hc-card-item entry {
  background: var(--surface-container-lowest);
  color: var(--on-surface);
  caret-color: var(--primary);
  border-radius: 999px;
  border: 1px solid var(--outline-variant);
  padding: 4px 12px;
  min-height: 30px;
  box-shadow: none;
}
.hc-find-pill entry:focus-within,
.hc-card-item entry:focus-within {
  border-color: var(--primary);
}
.hc-find-pill entry selection,
.hc-card-item entry selection,
.hc-composer-input selection,
label selection {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-modal-card {
  padding: 20px 24px;
  border-radius: 28px;
  background: var(--surface-container-high);
  color: var(--on-surface);
  border: 1px solid var(--outline-variant);
  box-shadow: 0 12px 40px rgba(0, 0, 0, 0.32);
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
.hc-memory-editor {
  padding: 10px;
  border-radius: 16px;
  background: var(--surface-container-lowest);
  border: 1px solid var(--outline-variant);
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
    use hey_computer::viewer_core::palette::parse_palette_json;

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
