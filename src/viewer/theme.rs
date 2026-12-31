//! Material Design 3 Expressive GTK4 theme engine for `hey-computer-viewer`.
//!
//! Translates [`hey_computer::viewer_core::palette::resolved_material_roles`]
//! (dynamic `~/.theme/palette.json` OKLCH tonal roles + Flexoki warm paper / dark
//! ink reading surface) into live GTK4 CSS matching Marius's `marius-wayland-shell`
//! / Waybar / swaync desktop setup and the `hey-computer` Android app.

use std::collections::HashMap;
use std::fmt::Write as _;

use hey_computer::viewer_core::palette::{WallpaperPalette, resolved_material_roles};
use markdown_reformed_gtk4::Palette as MarkdownPalette;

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

/// Build the complete Material Design 3 Expressive GTK4 stylesheet for the viewer.
pub fn build_css(palette: Option<&WallpaperPalette>, dark: bool, glass: bool) -> String {
    let roles = resolved_material_roles(palette, dark);
    let role_map: HashMap<&'static str, &str> =
        roles.iter().map(|(k, v)| (*k, v.as_str())).collect();

    let paper = if dark { "#100F0F" } else { "#F2F0E5" };
    let paper_card = if dark { "#1C1B1A" } else { "#FFFCF0" };
    let window_bg = if glass {
        if dark {
            "rgba(16, 15, 15, 0.86)"
        } else {
            "rgba(242, 240, 229, 0.88)"
        }
    } else {
        paper
    };

    let mut css = String::with_capacity(16_384);
    css.push_str(":root {\n");
    for (name, hex) in &roles {
        let short = name.strip_prefix("--md-sys-color-").unwrap_or(name);
        let _ = writeln!(css, "  --{short}: {hex};");
        let _ = writeln!(css, "  {name}: {hex};");
    }
    let _ = writeln!(css, "  --paper: {paper};");
    let _ = writeln!(css, "  --paper-card: {paper_card};");
    let _ = writeln!(css, "  --window-bg: {window_bg};");
    // Feed `markdown-reformed-gtk4` tokens directly from our M3 roles.
    let on_surface = role_map
        .get("--md-sys-color-on-surface")
        .copied()
        .unwrap_or("#100F0F");
    let on_surface_v = role_map
        .get("--md-sys-color-on-surface-variant")
        .copied()
        .unwrap_or("#575653");
    let primary = role_map
        .get("--md-sys-color-primary")
        .copied()
        .unwrap_or("#66800B");
    let on_primary = role_map
        .get("--md-sys-color-on-primary")
        .copied()
        .unwrap_or("#FFFCF0");
    let error = role_map
        .get("--md-sys-color-error")
        .copied()
        .unwrap_or("#AF3029");
    let surf_high = role_map
        .get("--md-sys-color-surface-container-high")
        .copied()
        .unwrap_or("#E6E4D9");
    let outline = role_map
        .get("--md-sys-color-outline-variant")
        .copied()
        .unwrap_or("#DAD8CE");
    let _ = writeln!(css, "  --md-on-surface: {on_surface};");
    let _ = writeln!(css, "  --md-on-surface-variant: {on_surface_v};");
    let _ = writeln!(css, "  --md-primary: {primary};");
    let _ = writeln!(css, "  --md-on-primary: {on_primary};");
    let _ = writeln!(css, "  --md-error: {error};");
    let _ = writeln!(css, "  --md-card: {paper_card};");
    let _ = writeln!(css, "  --md-surface-high: {surf_high};");
    let _ = writeln!(css, "  --md-outline: {outline};");
    css.push_str("}\n\n");

    css.push_str(VIEWER_M3E_CSS);
    css.push('\n');
    css.push_str(markdown_reformed_gtk4::base_css());
    css
}

const VIEWER_M3E_CSS: &str = r#"
window.hc-window {
  background: var(--window-bg);
  color: var(--on-surface);
  font-family: "Roboto", "Inter", "Cantarell", sans-serif;
}
window.hc-glass {
  background: none;
}
.hc-root {
  background: var(--window-bg);
  color: var(--on-surface);
}

/* ---- Expressive Floating Topbar ---- */
.hc-topbar-wrap {
  padding: 12px 18px 8px 18px;
}
.hc-topbar {
  background: var(--surface-container);
  border: 1px solid var(--outline-variant);
  border-radius: 28px;
  padding: 6px 12px 6px 8px;
  box-shadow: 0 4px 16px rgba(0, 0, 0, 0.10);
}
.hc-topbar-title {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 20px;
  font-weight: 500;
  color: var(--on-surface);
  margin-left: 6px;
}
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
.hc-id-chip {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 11.5px;
  font-weight: 600;
  padding: 3px 10px;
  min-height: 24px;
  border-radius: 999px;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
  border: none;
  box-shadow: none;
}
.hc-id-chip:hover {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-keycap {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 10.5px;
  font-weight: 600;
  padding: 1px 6px;
  border-radius: 7px;
  background: alpha(var(--on-surface), 0.08);
  color: var(--on-surface-variant);
}

/* ---- Main Reading Column ---- */
.hc-column {
  padding: 12px 28px 28px 28px;
}
.hc-empty-state {
  padding: 72px 24px;
}
.hc-empty-title {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 44px;
  font-weight: 400;
  letter-spacing: -0.015em;
  color: var(--on-surface);
  margin-bottom: 10px;
}
.hc-empty-sub {
  font-size: 15px;
  color: var(--on-surface-variant);
}

/* ---- Turn Cards ---- */
.hc-turn-card {
  margin-bottom: 24px;
}
.hc-turn-meta {
  margin-bottom: 8px;
}
.hc-meta-text {
  font-size: 12px;
  font-weight: 500;
  font-feature-settings: "tnum", "lnum";
  color: var(--on-surface-variant);
}
.hc-turn-prompt {
  padding: 14px 20px;
  margin-bottom: 14px;
  border-radius: 22px;
  background: var(--surface-container-low);
  border: 1px solid var(--outline-variant);
  color: var(--on-surface);
  font-size: 15px;
  line-height: 1.5;
}
.hc-turn-info-strip {
  padding: 10px 14px;
  margin-bottom: 12px;
  border-radius: 16px;
  background: var(--surface-container);
  border: 1px solid var(--outline-variant);
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 11.5px;
  color: var(--on-surface-variant);
}
.hc-activity-log {
  margin-bottom: 14px;
  padding: 10px 16px;
  border-radius: 18px;
  background: var(--surface-container-low);
  border: 1px solid var(--outline-variant);
}
.hc-activity-head {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--on-surface-variant);
}
.hc-activity-item {
  font-size: 12.5px;
  color: var(--on-surface-variant);
  padding: 2px 0;
}
.hc-question-card {
  margin-bottom: 16px;
  padding: 16px 20px;
  border-radius: 24px;
  background: var(--primary-container);
  color: var(--on-primary-container);
  border: 1px solid alpha(var(--primary), 0.35);
}
.hc-question-kicker {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.06em;
  color: var(--on-primary-container);
  opacity: 0.8;
}
.hc-question-text {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 22px;
  font-weight: 500;
  color: var(--on-primary-container);
  margin-top: 4px;
}
.hc-status-banner {
  margin-top: 12px;
  padding: 12px 16px;
  border-radius: 16px;
  background: var(--surface-container);
  border: 1px solid var(--outline-variant);
  font-size: 13.5px;
  color: var(--on-surface);
}
.hc-status-banner.hc-error {
  background: var(--error-container);
  color: var(--on-error-container);
  border-color: alpha(var(--error), 0.35);
}
.hc-queued-box {
  margin-top: 12px;
  padding: 10px 16px;
  border-radius: 16px;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
}
.hc-stream-dot {
  color: var(--primary);
  font-size: 14px;
}
.hc-project-banner {
  padding: 10px 16px;
  margin-bottom: 14px;
  border-radius: 20px;
  background: var(--secondary-container);
  color: var(--on-secondary-container);
}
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
  background: var(--paper-card);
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

/* ---- Floating Composer Dock ---- */
.hc-composer-wrap {
  padding: 6px 18px 12px 18px;
}
.hc-composer-dock {
  background: var(--surface-container-high);
  border: 1.5px solid var(--outline-variant);
  border-radius: 26px;
  padding: 8px 12px;
  box-shadow: 0 6px 24px rgba(0, 0, 0, 0.14);
}
.hc-composer-dock .hc-pill-btn {
  background: var(--surface-container-highest);
  color: var(--on-surface);
  min-height: 30px;
  padding: 4px 12px;
}
.hc-composer-dock .hc-pill-btn:hover {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-composer-dock .hc-pill-btn.hc-primary-filled {
  background: var(--primary);
  color: var(--on-primary);
}
.hc-composer-dock .hc-pill-btn.hc-accent {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-composer-dock:focus-within {
  border-color: var(--primary);
}
.hc-composer-input {
  background: transparent;
  color: var(--on-surface);
  font-size: 15px;
}
.hc-composer-input text {
  background: transparent;
  color: var(--on-surface);
}
.hc-changes-chip {
  padding: 5px 12px;
  margin-bottom: 8px;
  border-radius: 14px;
  background: var(--primary-container);
  color: var(--on-primary-container);
  font-size: 12.5px;
  font-weight: 500;
}

/* ---- Slide-Over 4-Tab M3 Expressive Drawer ---- */
.hc-scrim {
  background: rgba(16, 15, 15, 0.42);
}
.hc-drawer {
  background: var(--surface-container);
  color: var(--on-surface);
  border-right: 1px solid var(--outline-variant);
  border-radius: 0 28px 28px 0;
  padding: 14px;
  box-shadow: 8px 0 32px rgba(0, 0, 0, 0.28);
}
.hc-drawer-tab {
  padding: 7px 12px;
  border-radius: 999px;
  font-size: 12.5px;
  font-weight: 500;
  background: transparent;
  color: var(--on-surface-variant);
  border: none;
  box-shadow: none;
}
.hc-drawer-tab.hc-tab-active {
  background: var(--primary-container);
  color: var(--on-primary-container);
  font-weight: 700;
}
.hc-drawer-search {
  border-radius: 999px;
  padding: 6px 14px;
  background: var(--surface-container-highest);
  color: var(--on-surface);
  border: 1px solid transparent;
}
.hc-drawer-search:focus-within {
  border-color: var(--primary);
}
.hc-drawer-group-lbl {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 10.5px;
  font-weight: 700;
  letter-spacing: 0.06em;
  color: var(--on-surface-variant);
  margin: 10px 0 4px 8px;
}
.hc-drawer-row {
  padding: 10px 14px;
  border-radius: 10px;
  background: var(--surface-container-low);
  color: var(--on-surface);
  margin-bottom: 3px;
  transition: border-radius 140ms, background-color 140ms;
}
.hc-drawer-row.hc-row-first { border-top-left-radius: 18px; border-top-right-radius: 18px; }
.hc-drawer-row.hc-row-last { border-bottom-left-radius: 18px; border-bottom-right-radius: 18px; }
.hc-drawer-row:hover { background: var(--surface-container-high); }
.hc-drawer-row.hc-row-selected {
  border-radius: 22px;
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-drawer-row-title {
  font-size: 14px;
  font-weight: 600;
}
.hc-drawer-row-sub {
  font-size: 12px;
  color: var(--on-surface-variant);
}

/* ---- Schedules & Projects Overview / Detail Cards ---- */
.hc-overview-card {
  padding: 18px 20px;
  margin-bottom: 12px;
  border-radius: 22px;
  background: var(--surface-container-low);
  border: 1px solid var(--outline-variant);
}
.hc-overview-title {
  font-family: "Reforma 1969", "Reforma 2018", "EB Garamond", Georgia, serif;
  font-size: 23px;
  font-weight: 500;
  color: var(--on-surface);
}
.hc-meta-cell {
  padding: 8px 12px;
  border-radius: 14px;
  background: var(--surface-container);
}
.hc-meta-cell-lbl {
  font-family: "JetBrains Mono", "JetBrainsMono Nerd Font", monospace;
  font-size: 10.5px;
  font-weight: 700;
  color: var(--on-surface-variant);
}
.hc-meta-cell-val {
  font-size: 13px;
  font-weight: 500;
  color: var(--on-surface);
}

/* ---- Floating Find Pill, Popovers, Modals, Snackbars ---- */
.hc-find-pill {
  padding: 6px 12px;
  margin: 12px 18px;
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
.hc-drawer-search selection,
.hc-composer-input selection,
label selection {
  background: var(--primary-container);
  color: var(--on-primary-container);
}
.hc-drawer-search {
  caret-color: var(--primary);
  box-shadow: none;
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
  background: var(--paper-card);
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
  font-family: "Roboto", "Inter", "Cantarell", sans-serif;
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
        let light = build_css(Some(&wp), false, false);
        let dark = build_css(Some(&wp), true, true);
        assert!(light.contains("--md-sys-color-primary: #"));
        assert!(light.contains("--md-on-surface: #"));
        assert!(light.contains(".md-code-block"));
        assert!(dark.contains("--window-bg: rgba(16, 15, 15, 0.86)"));
        assert!(
            !light.contains("light-dark("),
            "GTK4 CSS must resolve light-dark()"
        );
        assert!(
            !dark.contains("light-dark("),
            "GTK4 CSS must resolve light-dark()"
        );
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
            let css = build_css(None, dark, false);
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
