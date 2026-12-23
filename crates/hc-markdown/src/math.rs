//! A formula as glyphs and lines to draw, for a client without MathML.
//!
//! The way is TeX to MathML, as for the desktop, and MathML to positions with
//! `formulary`. Its types stay in here, so that the crate can be replaced. Glyph
//! ids are those of the embedded font: a client must draw with the same file.
//!
//! `formulary` lays out tables with one fixed padding and knows nothing of the
//! classes that `viewer.css` aligns `=` signs by. So a table is laid out here,
//! by the rules of that stylesheet, and `formulary` sees an empty box of its
//! size, coloured so that its place can be found again.
//!
//! Whatever cannot be drawn completely is `None`, and the client shows the TeX.

use std::sync::OnceLock;

use formulary::{Item, LayoutOptions, MathFont};
use serde::Serialize;

use crate::mathml::mathml;

/// In em, with y downwards from the baseline and x from the left edge.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MathLayout {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub items: Vec<MathItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MathItem {
    /// `x` and `y` are where the glyph's origin goes, `size` is its font size.
    Glyph {
        id: u16,
        x: f32,
        y: f32,
        size: f32,
        /// Flipped about the middle of its advance.
        mirrored: bool,
    },
    /// A filled rectangle from its top left corner.
    Rule {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

/// Deeper formulas are refused: `formulary` recurses, and a stack overflow
/// cannot be caught.
const MAX_DEPTH: usize = 64;

pub fn layout_math(tex: &str, display: bool) -> Option<MathLayout> {
    let mut source = mathml(tex, display)?;
    for (written, wanted) in [
        // HTML, but not the XML that `formulary` reads.
        ("&nbsp;", "\u{a0}"),
        ("\"minsize=", "\" minsize="),
        // The font has only the other bar, which looks the same.
        ("‾", "¯"),
        // `formulary` does not put a combining stroke over its character.
        ("=\u{338}", "≠"),
        ("∈\u{338}", "∉"),
    ] {
        source = source.replace(written, wanted);
    }
    if !is_drawable(&source) {
        return None;
    }
    let mut tables = Vec::new();
    // The last table to open has no other inside it.
    while let Some(start) = source.rfind("<mtable") {
        let end = start + source[start..].find("</mtable>")?;
        let table = layout_table(&source[start..end], &tables)?;
        // The empty `<mi>` keeps it from counting as a space, which operators
        // next to it would be spaced by.
        let placeholder = format!(
            "<mpadded width=\"{}em\" height=\"{}em\" depth=\"{}em\" mathbackground=\"#{:06x}\"><mi></mi></mpadded>",
            table.width,
            table.ascent,
            table.descent,
            tables.len()
        );
        source.replace_range(start..end + "</mtable>".len(), &placeholder);
        tables.push(table);
    }
    layout_without_tables(&source, &tables)
}

/// Whether the font has every character, which `formulary` would skip without
/// a word, and nothing is nested too deep.
fn is_drawable(mathml: &str) -> bool {
    if mathml.contains('\u{338}') {
        return false;
    }
    let mut depth = 0usize;
    for part in mathml.split('<').skip(1) {
        let Some((tag, text)) = part.split_once('>') else {
            return false;
        };
        if tag.starts_with('/') {
            depth = depth.saturating_sub(1);
        } else if !tag.ends_with('/') {
            depth += 1;
        }
        if depth > MAX_DEPTH {
            return false;
        }
        if text.trim().is_empty() {
            continue;
        }
        let name = tag.split(' ').next().unwrap_or(tag);
        let token = format!("<math><{tag}>{text}</{name}></math>");
        let Some(drawn) = layout_without_tables(&token, &[]) else {
            return false;
        };
        if drawn.items.len() < text_len(text) {
            return false;
        }
    }
    true
}

/// The characters of an XML text that need a glyph.
fn text_len(text: &str) -> usize {
    let mut in_entity = false;
    text.trim()
        .chars()
        .filter(|&c| {
            let counts = !in_entity && !matches!(c, '\u{2061}'..='\u{2064}');
            in_entity = c == '&' || (in_entity && c != ';');
            counts
        })
        .count()
}

fn layout_without_tables(mathml: &str, tables: &[MathLayout]) -> Option<MathLayout> {
    let root = formulary::parse(mathml).ok()?;
    if !root.warnings.is_empty() {
        return None;
    }
    let layout = formulary::layout(&root, font(), &LayoutOptions { font_size: 1.0 });
    let mut items = Vec::with_capacity(layout.items.len());
    for item in layout.items {
        match item {
            Item::Glyph {
                id,
                x,
                y,
                size,
                mirrored,
                ..
            } => items.push(MathItem::Glyph {
                id: id.0,
                x,
                y,
                size,
                mirrored,
            }),
            Item::Rule { x, y, w, h, .. } => items.push(MathItem::Rule {
                x,
                y,
                width: w,
                height: h,
            }),
            Item::Background { x, y, h, color, .. } => {
                let index = u32::from_be_bytes([0, color.r, color.g, color.b]);
                let table = tables.get(index as usize)?;
                // Smaller than it was laid out if it stands in a script.
                let scale = h / (table.ascent + table.descent);
                let baseline = y + table.ascent * scale;
                items.extend(
                    table
                        .items
                        .iter()
                        .map(|item| item.moved(x, baseline, scale)),
                );
            }
            _ => return None,
        }
    }
    Some(MathLayout {
        width: layout.width,
        ascent: layout.ascent,
        descent: layout.descent,
        items,
    })
}

impl MathItem {
    fn moved(&self, dx: f32, dy: f32, scale: f32) -> Self {
        match *self {
            Self::Glyph {
                id,
                x,
                y,
                size,
                mirrored,
            } => Self::Glyph {
                id,
                x: dx + x * scale,
                y: dy + y * scale,
                size: size * scale,
                mirrored,
            },
            Self::Rule {
                x,
                y,
                width,
                height,
            } => Self::Rule {
                x: dx + x * scale,
                y: dy + y * scale,
                width: width * scale,
                height: height * scale,
            },
        }
    }
}

/// The part of `viewer.css` for the cells of a table, in em.
struct CellStyle {
    /// 0 is left, 1 is right.
    align: f32,
    left: f32,
    right: f32,
    vertical: f32,
}

fn cell_style(table_tag: &str, column: usize) -> CellStyle {
    let (align, left, right, vertical) = if table_tag.contains("menv-alignlike") {
        match column {
            0 => (1.0, 0.0, 0.0, 0.24),
            c if c % 2 == 0 => (1.0, 1.2, 0.0, 0.24),
            _ => (0.0, 0.0, 0.0, 0.24),
        }
    } else if table_tag.contains("menv-arraylike") {
        (0.5, 0.55, 0.55, 0.24)
    } else if table_tag.contains("menv-cells-left") {
        (0.0, if column == 0 { 0.25 } else { 0.55 }, 0.55, 0.22)
    } else {
        // The browsers' own: `padding: 0.5ex 0.4em`.
        (0.5, 0.4, 0.4, 0.23)
    };
    CellStyle {
        align,
        left,
        right,
        vertical,
    }
}

/// `mathml` is a table without its end tag, as `pulldown-latex` writes it.
fn layout_table(mathml: &str, tables: &[MathLayout]) -> Option<MathLayout> {
    let (tag, _) = mathml.split_once('>')?;
    let mut rows = Vec::new();
    for row in mathml.split("<mtr").skip(1) {
        let mut cells = Vec::new();
        for cell in row.split("<mtd").skip(1) {
            let (_, content) = cell.split_once('>')?;
            let (content, _) = content.split_once("</mtd>")?;
            let content = format!("<math displaystyle=\"false\">{content}</math>");
            cells.push(layout_without_tables(&content, tables)?);
        }
        rows.push(cells);
    }

    let mut widths: Vec<f32> = Vec::new();
    for (column, cell) in rows.iter().flat_map(|row| row.iter().enumerate()) {
        if column == widths.len() {
            widths.push(0.0);
        }
        widths[column] = widths[column].max(cell.width);
    }

    let mut items = Vec::new();
    let mut width = 0.0f32;
    let mut y = 0.0;
    for row in &rows {
        let max = |of: fn(&MathLayout) -> f32| row.iter().map(of).fold(0.0, f32::max);
        let vertical = cell_style(tag, 0).vertical;
        let baseline = y + vertical + max(|cell| cell.ascent);
        let mut x = 0.0;
        for (column, cell) in row.iter().enumerate() {
            let style = cell_style(tag, column);
            let dx = x + style.left + (widths[column] - cell.width) * style.align;
            items.extend(cell.items.iter().map(|item| item.moved(dx, baseline, 1.0)));
            x += style.left + widths[column] + style.right;
        }
        width = width.max(x);
        y = baseline + max(|cell| cell.descent) + vertical;
    }

    // The middle is on the axis, as that of a fraction is.
    let descent = (y / 2.0 - axis_height()).max(0.0);
    let ascent = y - descent;
    Some(MathLayout {
        width,
        ascent,
        descent,
        items: items
            .iter()
            .map(|item| item.moved(0.0, -ascent, 1.0))
            .collect(),
    })
}

fn font() -> &'static MathFont<'static> {
    static FONT: OnceLock<MathFont<'static>> = OnceLock::new();
    FONT.get_or_init(|| {
        let data = include_bytes!("../../../assets/fonts/Euler-Math.otf");
        MathFont::new(data, 0).expect("the embedded font has a MATH table")
    })
}

/// How far above the baseline fraction bars and minus signs are. `formulary`
/// does not tell, so it is read off a fraction.
fn axis_height() -> f32 {
    static AXIS: OnceLock<f32> = OnceLock::new();
    *AXIS.get_or_init(|| {
        let fraction = "<math><mfrac><mn>1</mn><mn>2</mn></mfrac></math>";
        let layout = layout_without_tables(fraction, &[]).expect("a fraction");
        layout
            .items
            .iter()
            .find_map(|item| match item {
                MathItem::Rule { y, height, .. } => Some(-(y + height / 2.0)),
                MathItem::Glyph { .. } => None,
            })
            .expect("a fraction bar")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The glyphs as (id, x, y).
    fn glyphs(layout: &MathLayout) -> Vec<(u16, f32, f32)> {
        layout
            .items
            .iter()
            .filter_map(|item| match *item {
                MathItem::Glyph { id, x, y, .. } => Some((id, x, y)),
                MathItem::Rule { .. } => None,
            })
            .collect()
    }

    fn glyph_id(tex: &str) -> u16 {
        glyphs(&layout_math(tex, false).unwrap())[0].0
    }

    #[test]
    fn a_fraction_is_centered_on_its_bar() {
        let layout = layout_math(r"\frac{a}{b}", true).unwrap();
        let [(_, _, above), (_, _, below)] = glyphs(&layout)[..] else {
            panic!("{layout:?}");
        };
        let bar = layout.items.iter().find_map(|item| match *item {
            MathItem::Rule { y, width, .. } => Some((y, width)),
            MathItem::Glyph { .. } => None,
        });
        let (y, width) = bar.unwrap();
        assert!(above < y && y < below, "{layout:?}");
        assert_eq!(width, layout.width);
    }

    #[test]
    fn display_operators_are_larger_and_carry_their_limits_above_and_below() {
        let tex = r"\sum_{n=1}^{\infty} n";
        let (display, inline) = (layout_math(tex, true), layout_math(tex, false));
        assert!(display.unwrap().ascent > 1.4 * inline.unwrap().ascent);

        let integral = layout_math(r"\int_0^1 x\,dx", true).unwrap();
        assert!(integral.ascent > 1.0 && integral.descent > 0.5);
    }

    #[test]
    fn inline_math_sits_on_the_baseline() {
        let layout = layout_math("a + b", false).unwrap();
        assert!(glyphs(&layout).iter().all(|&(_, _, y)| y == 0.0));
        assert!(layout.descent < 0.1, "{layout:?}");
    }

    #[test]
    fn aligned_lines_up_the_equals_signs() {
        let layout = layout_math(
            r"\begin{aligned} a &= b \\ c + d &= \frac{e}{f} \end{aligned}",
            true,
        )
        .unwrap();
        let equals = glyph_id("=");
        let at: Vec<_> = glyphs(&layout)
            .into_iter()
            .filter(|glyph| glyph.0 == equals)
            .collect();
        assert_eq!(at.len(), 2);
        assert!((at[0].1 - at[1].1).abs() < 1e-4, "{at:?}");
        assert!(at[0].2 < 0.0 && at[1].2 > 0.0, "{at:?}");
        // `a` ends where the sign's own space begins.
        let (_, a, _) = glyphs(&layout)[0];
        assert!(at[0].1 - a < 1.0, "{layout:?}");
    }

    #[test]
    fn cases_are_left_aligned_and_matrices_centered() {
        let column = |tex: &str, ids: [&str; 2]| {
            let layout = layout_math(tex, true).unwrap();
            ids.map(|id| {
                let id = glyph_id(id);
                glyphs(&layout).iter().find(|g| g.0 == id).unwrap().1
            })
        };
        let [x, y] = column(r"\begin{cases} x & a \\ y + 1 & b \end{cases}", ["x", "y"]);
        assert!((x - y).abs() < 1e-4);
        let [x, y] = column(r"\begin{pmatrix} x \\ y + 1 \end{pmatrix}", ["x", "y"]);
        assert!(x > y + 0.5);
    }

    #[test]
    fn fences_grow_around_a_table_and_a_nested_one_stays_inside() {
        let one = layout_math(r"\begin{pmatrix} a \end{pmatrix}", true).unwrap();
        let two = layout_math(r"\begin{pmatrix} a \\ b \end{pmatrix}", true).unwrap();
        assert!(two.ascent > one.ascent + 0.3);

        let nested = r"\begin{pmatrix} \begin{pmatrix} a & b \end{pmatrix} \\ c \end{pmatrix}";
        let layout = layout_math(nested, true).unwrap();
        for (_, x, y) in glyphs(&layout) {
            assert!((0.0..layout.width).contains(&x), "{layout:?}");
            assert!((-layout.ascent..=layout.descent).contains(&y), "{layout:?}");
        }
    }

    #[test]
    fn a_table_in_a_script_is_as_small_as_the_script() {
        let layout = layout_math(r"\sum_{\substack{i \\ j}} a", true).unwrap();
        let i = glyph_id("i");
        let size = layout.items.iter().find_map(|item| match *item {
            MathItem::Glyph { id, size, .. } if id == i => Some(size),
            _ => None,
        });
        assert!(size.unwrap() < 0.8, "{layout:?}");
    }

    #[test]
    fn what_pulldown_latex_writes_as_loose_html_is_drawn() {
        for tex in [
            r"a \lt b",
            "a < b",
            r"x \text{ if } y",
            r"\text{a \& b}",
            r"\big( x \big)",
            r"\bar{x}",
            r"a \not= b",
        ] {
            assert!(layout_math(tex, false).is_some(), "{tex}");
        }
    }

    #[test]
    fn what_cannot_be_drawn_completely_is_none() {
        for tex in [
            "",
            r"\notacommand{x}",
            r"\frac{a}{",
            r"\text{漢}",
            r"x + \text{Größe}",
            r"\not\subset",
        ] {
            assert_eq!(layout_math(tex, true), None, "{tex}");
        }
    }

    /// On a stack as small as an Android thread's.
    #[test]
    fn deep_nesting_is_refused_before_it_overflows_the_stack() {
        let run = || {
            for (open, close) in [("{", "}"), (r"\sqrt{", "}"), ("x^{", "}")] {
                let tex = format!("{}x{}", open.repeat(5000), close.repeat(5000));
                assert_eq!(layout_math(&tex, true), None, "{open}");
                let tex = format!("{}x{}", open.repeat(20), close.repeat(20));
                assert!(layout_math(&tex, true).is_some(), "{open}");
                // Up to the limit, wherever it is for this command.
                for n in 21..=MAX_DEPTH {
                    layout_math(&format!("{}x{}", open.repeat(n), close.repeat(n)), true);
                }
            }
        };
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(run)
            .unwrap()
            .join()
            .unwrap();
    }
}
