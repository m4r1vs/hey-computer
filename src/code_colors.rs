//! How code looks: `assets/code.json`, the only place where the colors of
//! [`Token`]s are written down. They are those of Marius's Neovim, by day and by
//! night (`assets/AGENTS.md` says where they come from).
//!
//! The macOS and the Android app read the file themselves. A web page needs a style
//! sheet, which [`style_sheet`] writes: exports get it when they are made, and
//! `assets/viewer.css`, which both desktops load as it is, holds a copy that a test
//! here keeps equal.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::highlight::Token;

const RAW_JSON: &str = include_str!("../assets/code.json");

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub light: String,
    pub dark: String,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub bold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    /// Light, whatever the reader's screen is.
    White,
    /// What `color-scheme` says.
    Themed,
}

fn looks() -> &'static BTreeMap<String, Look> {
    static LOOKS: OnceLock<BTreeMap<String, Look>> = OnceLock::new();
    LOOKS.get_or_init(|| {
        serde_json::from_str(RAW_JSON).expect("assets/code.json has a look for each token")
    })
}

/// Of a class like `tk-kw`, its look.
fn look(token: Token) -> &'static Look {
    let name = token.css_class().trim_start_matches("tk-");
    &looks()[name]
}

/// `--tk-*` and the rules of `.tk-*`.
pub fn style_sheet(paper: Paper) -> String {
    let mut css = String::from(":root {\n");
    for token in Token::ALL {
        let Look { light, dark, .. } = look(token);
        let class = token.css_class();
        let _ = match paper {
            Paper::White => writeln!(css, "  --{class}: {light};"),
            Paper::Themed => writeln!(css, "  --{class}: light-dark({light}, {dark});"),
        };
    }
    css.push_str("}\n\n");
    for token in Token::ALL {
        let class = token.css_class();
        let look = look(token);
        let bold = if look.bold { " font-weight: 700;" } else { "" };
        let italic = if look.italic {
            " font-style: italic;"
        } else {
            ""
        };
        let _ = writeln!(css, ".{class} {{ color: var(--{class});{bold}{italic} }}");
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_has_one_look_and_no_look_is_left_over() {
        let mut names: Vec<_> = Token::ALL
            .iter()
            .map(|token| {
                serde_json::to_value(token)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        names.sort();
        assert_eq!(names, looks().keys().cloned().collect::<Vec<_>>());
        for token in Token::ALL {
            // The class is the name on the wire, which `widgets.js` puts behind `tk-`.
            let name = serde_json::to_value(token).unwrap();
            assert_eq!(token.css_class(), format!("tk-{}", name.as_str().unwrap()));
            for color in [&look(token).light, &look(token).dark] {
                let digits = color.strip_prefix('#').expect("a color like #aabbcc");
                assert!(
                    digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()),
                    "{color}"
                );
            }
        }
    }

    #[test]
    fn the_stylesheet_of_the_desktops_has_these_colors_and_no_others() {
        let css = include_str!("../assets/viewer.css");
        let expected = style_sheet(Paper::Themed);
        assert!(
            css.contains(&expected),
            "assets/viewer.css needs this block:\n{expected}"
        );
        let rest = css.replacen(&expected, "", 1);
        for (at, _) in rest.match_indices("tk-") {
            let from = rest[..at].rfind('\n').map_or(0, |line| line + 1);
            let line = rest[from..].lines().next().unwrap_or_default().trim();
            // Whoever wants a color may ask for it, but nobody gives a second one.
            assert!(
                !line.starts_with("--tk-") && !line.starts_with('.'),
                "assets/viewer.css: {line}"
            );
        }
        let extra = include_str!("../assets/markdown.css");
        assert!(
            !extra.contains("tk-"),
            "assets/markdown.css has colors of code"
        );
    }

    #[test]
    fn a_drawn_page_inside_of_an_answer_gets_every_color() {
        let js = include_str!("../assets/widgets.js");
        for token in Token::ALL {
            assert!(
                js.contains(&format!("\"--{}\",", token.css_class())),
                "{token:?}"
            );
        }
        assert_eq!(js.matches("\"--tk-").count(), Token::ALL.len());
    }

    #[test]
    fn a_card_of_the_desktops_knows_every_token() {
        let js = include_str!("../assets/widgets.js");
        let (_, list) = js.split_once("const TOKENS = [").expect("the list");
        let (list, _) = list.split_once(']').expect("its end");
        let known: Vec<_> = list
            .split(',')
            .map(|name| format!("tk-{}", name.trim().trim_matches('"')))
            .collect();
        assert_eq!(known, Token::ALL.map(Token::css_class));
    }

    #[test]
    fn an_export_is_light_without_asking_the_browser() {
        let css = style_sheet(Paper::White);
        assert!(css.contains("  --tk-kw: #ad8301;\n"), "{css}");
        assert!(css.contains(".tk-comment { color: var(--tk-comment); font-style: italic; }\n"));
        assert!(!css.contains("light-dark"));
    }
}
