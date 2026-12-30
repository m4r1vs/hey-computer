//! How code looks: `assets/code.json`, the only place where the colors of
//! [`Token`](crate::highlight::Token)s are written down. They are those of
//! Marius's Neovim, by day and by night (`assets/AGENTS.md` says where they
//! come from).
//!
//! The color table and stylesheet generator live in [`markdown_reformed::colors`]
//! and are re-exported here; tests below keep `assets/code.json`,
//! `assets/fonts/Euler-Math.otf`, `assets/viewer.css`, `assets/markdown.css`,
//! `assets/widgets.js`, and the Android Markdown golden fixture in lockstep.

pub use markdown_reformed::colors::{Look, Paper, look, looks, style_sheet};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::Token;

    const GOLDEN: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/android/app/src/test/resources/markdown-golden.json"
    );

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
    fn assets_code_json_matches_markdown_reformed() {
        assert_eq!(
            include_str!("../assets/code.json"),
            markdown_reformed::CODE_COLORS_JSON,
            "assets/code.json drifted from markdown-reformed::CODE_COLORS_JSON"
        );
    }

    #[test]
    fn assets_euler_math_font_matches_markdown_reformed() {
        assert_eq!(
            include_bytes!("../assets/fonts/Euler-Math.otf").as_slice(),
            markdown_reformed::EULER_MATH_FONT,
            "assets/fonts/Euler-Math.otf drifted from markdown-reformed::EULER_MATH_FONT"
        );
    }

    /// The Android app's models are tested against `markdown-golden.json`, so it
    /// must match what `markdown_reformed::parse` produces for `golden.md`.
    #[test]
    fn android_markdown_golden_file_is_current() {
        let document =
            markdown_reformed::parse(include_str!("../tests/fixtures/markdown/golden.md"));
        let json = serde_json::to_string_pretty(&document).unwrap() + "\n";
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(GOLDEN, &json).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(GOLDEN).unwrap(),
            json,
            "run `UPDATE_GOLDEN=1 cargo test --lib android_markdown_golden_file_is_current`"
        );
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
