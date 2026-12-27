//! Which widget goes into which `::widget[<id-or-kind>]` slot of an answer,
//! and the answer without its slots.
//!
//! `assets/widgets.js` (`mountTurnWidgets`) has the same rules for the web
//! views, and `tests/fixtures/widget-slots.json` holds the cases for every
//! host: a new rule starts there.

use std::ops::Range;

use crate::pieces::{prepare, slot_ranges};

/// Both sides by their index in what [`claim_slots`] was given, since neither
/// a target nor a widget's id has to be unique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotClaims {
    /// For each slot its widget. `None` while the widget is still to come, or
    /// for good once the answer is complete.
    pub slots: Vec<Option<usize>>,
    /// The widgets without a slot, which belong below the answer.
    pub unplaced: Vec<usize>,
}

/// Give each widget, an `(id, kind)`, in order the first free slot that names
/// its id, or else the first free one that names its kind. The id here is the
/// name that Computer wrote: `slot` of a widget that has one, else its `id`.
///
/// Names are compared without the ASCII space around them and by their ASCII
/// lower case. The JS trims and lowers by Unicode, which makes no difference
/// for what the parser accepts as a target, except for a few odd ids such as
/// one with a Kelvin sign for its `k`.
///
/// Later widgets change nothing for the earlier ones. A later slot can: a
/// widget moves from the slot of its kind, or from below the answer, to the
/// one with its id. So claim again whenever the answer grows.
pub fn claim_slots(targets: &[&str], widgets: &[(&str, &str)]) -> SlotClaims {
    let mut slots = vec![None; targets.len()];
    let mut unplaced = Vec::new();
    for (index, (id, kind)) in widgets.iter().enumerate() {
        let free_slot = |name: &str| {
            (0..targets.len()).find(|&slot| slots[slot].is_none() && names(targets[slot], name))
        };
        match free_slot(id).or_else(|| free_slot(kind)) {
            Some(slot) => slots[slot] = Some(index),
            None => unplaced.push(index),
        }
    }
    SlotClaims { slots, unplaced }
}

fn names(target: &str, name: &str) -> bool {
    let name = name.trim_ascii();
    !name.is_empty() && target.trim_ascii().eq_ignore_ascii_case(name)
}

/// The Markdown of an answer without its slots, for wherever it goes without
/// its widgets: a slot is a place, and nobody should read or paste one. What
/// only looks like a slot stays (in code, in a quote, in a list). Empty if
/// there was nothing else.
pub fn without_slots(markdown: &str) -> String {
    if !markdown.contains("::widget[") {
        return markdown.to_string();
    }
    let safe = prepare(markdown);
    let mut out = markdown.to_string();
    // From the last one on, so that the ones before keep their place.
    for slot in slot_ranges(&safe).into_iter().rev() {
        if let Some(own) = same_place(&safe, slot, markdown) {
            cut(&mut out, own);
        }
    }
    out
}

/// Where `range` of `safe` is in the `markdown` that [`prepare`] made it from.
/// That moves text and escapes some, but it keeps the order and leaves a slot
/// as it is, so it is the same one of all places that read alike.
fn same_place(safe: &str, range: Range<usize>, markdown: &str) -> Option<Range<usize>> {
    let slot = &safe[range.clone()];
    if safe.matches(slot).count() != markdown.matches(slot).count() {
        return None;
    }
    let before = safe[..range.start].matches(slot).count();
    let (start, _) = markdown.match_indices(slot).nth(before)?;
    Some(start..start + slot.len())
}

/// Take `slot` out, with its line if there is nothing else on it. What stood
/// around it is still apart by a blank line, and by no more than before.
fn cut(text: &mut String, slot: Range<usize>) {
    let line_start = text[..slot.start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[slot.end..]
        .find('\n')
        .map_or(text.len(), |at| slot.end + at + 1);
    let is_alone = text[line_start..slot.start].trim().is_empty()
        && text[slot.end..line_end].trim().is_empty();
    if !is_alone {
        text.replace_range(slot, "");
        return;
    }
    let before = &text[..line_start];
    let after = &text[line_end..];
    if after.trim().is_empty() {
        let end = before.trim_end().len();
        text.truncate(end);
        return;
    }
    let is_apart = before
        .lines()
        .next_back()
        .is_none_or(|line| line.trim().is_empty());
    // Not into the indentation of the next line, which can mean code.
    let blank: usize = after
        .split_inclusive('\n')
        .take_while(|line| line.trim().is_empty())
        .map(str::len)
        .sum();
    let end = line_end + if is_apart { blank } else { 0 };
    text.replace_range(line_start..end, "");
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::tree::{Block, parse};

    /// The blocks are those of the answer without its slots.
    fn stripped(markdown: &str) -> String {
        let out = without_slots(markdown);
        let mut blocks = parse(markdown).blocks;
        blocks.retain(|block| !matches!(block, Block::WidgetSlot { .. }));
        assert_eq!(parse(&out).blocks, blocks, "{markdown}\n---\n{out}");
        assert_eq!(without_slots(&out), out, "{markdown}");
        out
    }

    #[test]
    fn slots_go_with_their_line() {
        for (markdown, expected) in [
            ("Hi", "Hi"),
            ("One\n\n::widget[a]\n\nTwo\n", "One\n\nTwo\n"),
            ("One\r\n\r\n::widget[a]\r\n\r\nTwo", "One\r\n\r\nTwo"),
            ("One\n\n::widget[a]\n\n::widget[b]\n\n\nTwo", "One\n\nTwo"),
            ("One\n\n  ::widget[ a ]  \n\n    code", "One\n\n    code"),
            ("# One\n::widget[a]\n\nTwo", "# One\n\nTwo"),
            ("# One\n::widget[a]\n# Two", "# One\n# Two"),
            ("::widget[a]\n\nTwo", "Two"),
            ("One\n\n::widget[a]\n", "One"),
            ("One\n\n::widget[a]", "One"),
        ] {
            assert_eq!(stripped(markdown), expected, "{markdown:?}");
        }
    }

    #[test]
    fn only_slots_leave_nothing() {
        for markdown in ["::widget[a]", "\n::widget[a]\n\n::widget[a]\n\n"] {
            assert_eq!(stripped(markdown), "", "{markdown:?}");
        }
    }

    #[test]
    fn what_only_looks_like_a_slot_stays() {
        for markdown in [
            "```\n::widget[a]\n```",
            "    ::widget[a]",
            "`::widget[a]`",
            "- ::widget[a]\n- b",
            "> ::widget[a]",
            "> [!TIP]\n> ::widget[a]",
            "Text ::widget[a]",
            "One\n::widget[a]",
            "::widget[a b]",
            "<details><summary>S</summary>\n\n::widget[a]\n\n</details>",
        ] {
            assert_eq!(stripped(markdown), markdown);
        }
    }

    /// The same text is a slot here and none there.
    #[test]
    fn the_right_one_of_several_goes() {
        let markdown = "```\n::widget[a]\n```\n\n::widget[a]\n\n\
                        <details><summary>`::widget[a]` <b>S</b></summary>\n\n::widget[a]\n\n</details>\n\n\
                        > ::widget[a]\n\n<b> & ::widget[a]\n\n::widget[a]\n\nEnd ![x](javascript:a)";
        assert_eq!(
            stripped(markdown),
            "```\n::widget[a]\n```\n\n\
             <details><summary>`::widget[a]` <b>S</b></summary>\n\n::widget[a]\n\n</details>\n\n\
             > ::widget[a]\n\n<b> & ::widget[a]\n\nEnd ![x](javascript:a)"
        );
        assert_eq!(
            stripped("<details><summary>S</summary>x</details>::widget[a]\n\nEnd"),
            "<details><summary>S</summary>x</details>\n\nEnd"
        );
    }

    #[test]
    fn whole_answers_keep_everything_else() {
        for markdown in [
            include_str!("../tests/slots.md"),
            include_str!("../tests/golden.md"),
            include_str!("../tests/parts.md"),
        ] {
            stripped(markdown);
            // And at every point while it streams.
            for (at, _) in markdown.match_indices('\n') {
                stripped(&markdown[..at]);
            }
        }
    }

    #[test]
    fn every_case_of_the_shared_fixture() {
        let fixture = include_str!("../../../tests/fixtures/widget-slots.json");
        let cases: Vec<Value> = serde_json::from_str(fixture).unwrap();
        assert!(!cases.is_empty());
        for case in &cases {
            let list = |key: &str| case[key].as_array().unwrap();
            let index = |value: &Value| value.as_u64().unwrap() as usize;
            let targets: Vec<_> = list("slots").iter().map(|t| t.as_str().unwrap()).collect();
            let widgets: Vec<_> = list("widgets")
                .iter()
                .map(|w| {
                    let name = w["slot"].as_str().or(w["id"].as_str());
                    (name.unwrap(), w["kind"].as_str().unwrap())
                })
                .collect();
            let expected = SlotClaims {
                slots: list("claims")
                    .iter()
                    .map(|claim| (!claim.is_null()).then(|| index(claim)))
                    .collect(),
                unplaced: list("unplaced").iter().map(index).collect(),
            };
            assert_eq!(
                claim_slots(&targets, &widgets),
                expected,
                "{}",
                case["name"]
            );
        }
    }
}
