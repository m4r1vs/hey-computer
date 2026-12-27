//! `distill_diff`: changes to memory that Computer proposes, to be ticked
//! and approved.
//!
//! Approving writes to the person's memory, so this kind is strict about the
//! rule of the module: a hunk can be ticked, and is among the arguments of
//! the approval, only if the card shows all of it.
//!
//! No hunk is too long by itself: a change of any size has to stay possible
//! to approve. What bounds the card is how much text it holds in all. A hunk
//! goes in whole or, when the room is used up, not at all, and then the card
//! says so and says what to do. A long one starts folded away, which is
//! still shown.
//!
//! What is approved is written to a file, and the old text of a change is
//! looked for in it, so nothing of a hunk is changed on the way: a hunk with
//! characters that nobody would see is shown with them written out, and
//! cannot be approved. The file, a section and a skill are named as the data
//! names them, or the row cannot be approved either.
//!
//! The data may carry `accepted` on a hunk and on the skill draft: whether it
//! is ticked. Without it everything is, as it always was.
//!
//! The lines are not colored as Markdown. Measured, that was 98 % of what
//! reading such a card cost (17 ms for a full one, against 0.3 ms), and all
//! it marked in memory entries was the headings.

use super::super::data::{self, Obj, line, named, para, some, spelled, unseen};
use super::super::host::{HostAction, MemoryHunk, SkillDraft};
use super::super::limits::{SUBTITLE_CHARS, TITLE_CHARS};
use super::super::tree::{DiffLine, DiffOp, Icon, Node};
use super::{Build, Item, capital, lines, main_button, note, raw, section as part, shown, tidy};

/// Every line of a memory file at its usual size as a hunk of its own, and
/// half as many again. Each is one more thing to tick, of which a card has
/// `EXPANDED_NAMED`.
const HUNKS: usize = 150;
/// A hunk of more lines starts folded away.
const FOLD_LINES: usize = 12;

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    let memory = &crate::copy::shared().sections.memory;
    let (target, target_named) = named(&data.text("targetFile"), SUBTITLE_CHARS);
    build.subtitle = some(target.clone());

    let skipped = data.int("skippedScheduledTurns").unwrap_or(0);
    if skipped > 0 {
        build.push(note(format!("{skipped} scheduled turns skipped")));
    }

    let (listed, hidden) = shown(data.list("memoryHunks"), HUNKS);
    let mut rows = Vec::new();
    let mut hunks = Vec::new();
    let mut delta: i64 = 0;
    for (i, hunk) in listed {
        let hunk = Obj::of(hunk);
        let kind = some(line(&hunk.text("kind"), 24).to_lowercase()).unwrap_or("add".to_string());
        let (section, section_named) = named(&hunk.text("section"), TITLE_CHARS);
        let before = tidy(&raw(hunk, "before"));
        let after = tidy(&raw(hunk, "after"));
        // What the card shows of them: the text itself, unless there is
        // something in it that would not show.
        let odd = unseen(&before).or(unseen(&after)).is_some();
        let (old, new) = if odd {
            (spelled(&before), spelled(&after))
        } else {
            (before.clone(), after.clone())
        };
        let fits = build.takes(&[&old, &new]);

        let mut item = Item::titled(if section.is_empty() {
            memory.clone()
        } else {
            heading(&section).to_string()
        });
        item.meta = Some(capital(&kind));
        item.subtitle = some(line(&hunk.text("reason"), SUBTITLE_CHARS));
        let mut diff = Vec::new();
        for (op, side) in [(DiffOp::Del, &old), (DiffOp::Add, &new)] {
            if fits && !side.trim().is_empty() {
                diff.extend(
                    lines(side, "")
                        .into_iter()
                        .map(|runs| DiffLine { op, runs }),
                );
            }
        }
        let changes = !diff.is_empty();
        if changes {
            let count = diff.len();
            let diff = Node::Diff {
                lang: None,
                before: String::new(),
                after: String::new(),
                lines: diff,
            };
            item.children.push(if count > FOLD_LINES {
                Node::Disclosure {
                    title: format!("{count} lines"),
                    open: false,
                    children: vec![diff],
                }
            } else {
                diff
            });
        }

        let known = matches!(kind.as_str(), "add" | "update" | "remove" | "prune");
        let refused = if !known {
            Some("This kind of change cannot be applied from here.".to_string())
        } else if !fits {
            Some(no_room(&[&old, &new], build.done()))
        } else if !changes {
            Some("This changes nothing.".to_string())
        } else if kind == "add" && !before.trim().is_empty() {
            Some(
                "This adds something and also takes something away, so it cannot be approved from here."
                    .to_string(),
            )
        } else if matches!(kind.as_str(), "remove" | "prune") && before.trim().is_empty() {
            Some(
                "This does not say what to take away, so it cannot be approved from here."
                    .to_string(),
            )
        } else if odd {
            Some(UNSEEN.to_string())
        } else if !section_named {
            Some(
                "The name of its section cannot be shown as it is, so this cannot be approved from here."
                    .to_string(),
            )
        } else {
            None
        };
        match refused {
            Some(why) => item.children.push(note(why)),
            None => {
                let name = format!("hunk.{i}");
                delta += after.chars().count() as i64 - before.chars().count() as i64;
                item = item.tick(name.clone(), hunk.flag("accepted").unwrap_or(true));
                hunks.push((
                    name,
                    MemoryHunk {
                        id: data::id(&hunk.text("id")).unwrap_or_else(|| format!("hunk-{i}")),
                        kind,
                        section,
                        before,
                        after,
                    },
                ));
            }
        }
        rows.push(item.node());
    }

    let used = data.int("memoryUsedChars").unwrap_or(0).max(0);
    let max = data.int("memoryMaxChars").unwrap_or(0).max(0);
    if max > 0 {
        let fits = |n: i64| u32::try_from(n).unwrap_or(u32::MAX);
        build.push(Node::Progress {
            value: fits(used.min(max)),
            max: fits(max),
            label: Some(format!("{memory}: {used} / {max} chars")),
        });
        if !hunks.is_empty() && !build.done() {
            let sign = if delta >= 0 { "+" } else { "" };
            build.push(note(format!(
                "With every change: {} chars ({sign}{delta})",
                used.saturating_add(delta).max(0)
            )));
        }
    }
    if hidden > 0 && build.done() {
        rows.push(note(format!("+{hidden} more not shown")));
    } else if hidden > 0 {
        let them = if hidden == 1 { "it" } else { "they" };
        rows.push(note(format!(
            "+{hidden} more not shown, so {them} cannot be approved from here. Approve these first, then ask Computer to propose the rest again."
        )));
    }
    if !rows.is_empty() {
        let mut children = Vec::new();
        if !hunks.is_empty() {
            children.push(Node::Count {
                of: "hunk".to_string(),
                label: "selected".to_string(),
            });
        }
        children.push(Node::List { children: rows });
        build.push(part("Changes", children));
    }

    let draft = data.obj("skillDraft");
    let mut skill = None;
    if draft.is_some() {
        let path = line(&draft.text("path"), TITLE_CHARS);
        // The name decides where the skill is saved, and the path only if
        // there is no name. So that is the title, and the path is a remark.
        let (name, name_named) = named(
            &some(draft.text("name")).unwrap_or_else(|| draft.text("path")),
            TITLE_CHARS,
        );
        let preview = tidy(&raw(draft, "previewMarkdown"));
        let odd = unseen(&preview).is_some();
        let preview_shown = if odd {
            spelled(&preview)
        } else {
            preview.clone()
        };
        let mut item = Item::titled(if name.is_empty() {
            "Skill draft"
        } else {
            name.as_str()
        });
        if path != name && !path.is_empty() {
            item.children.push(note(path));
        }
        item.meta = draft
            .int("occurrences")
            .filter(|n| *n > 0)
            .map(|n| format!("{n}× repeated"));
        item.subtitle = some(para(&draft.text("summary"), SUBTITLE_CHARS));
        if !preview.trim().is_empty() {
            if build.takes(&[&preview_shown]) {
                item.children.push(Node::Disclosure {
                    title: "Preview SKILL.md".to_string(),
                    open: false,
                    children: vec![Node::Code {
                        lang: None,
                        text: String::new(),
                        lines: lines(&preview_shown, ""),
                    }],
                });
                if odd {
                    item.children.push(note(UNSEEN));
                } else if !name_named {
                    item.children.push(note(
                        "The name of this skill cannot be shown as it is, so it cannot be approved from here.",
                    ));
                } else if !name.is_empty() {
                    item = item.tick("skill", draft.flag("accepted").unwrap_or(true));
                    skill = Some((
                        "skill".to_string(),
                        SkillDraft {
                            name,
                            preview_markdown: preview,
                        },
                    ));
                }
            } else {
                item.children
                    .push(note(no_room(&[&preview_shown], build.done())));
            }
        }
        build.push(part(
            "New skill",
            vec![Node::List {
                children: vec![item.node()],
            }],
        ));
    }

    if build.done() {
        // The state of the card says it.
    } else if hunks.is_empty() && skill.is_none() {
        // Nothing to approve, and each row says why.
    } else if target.is_empty() || !target_named {
        build.push(note(
            "The card does not name the memory file as it is, so nothing can be approved from here. Ask Computer to propose the changes again.",
        ));
    } else {
        let action = build.host(
            "approve",
            HostAction::MemoryApprove {
                target_file: target,
                hunks,
                skill,
            },
        );
        build.push(main_button(
            "approve",
            "Approve selected",
            Some(Icon::Check),
            action,
        ));
    }
}

/// A section as the card calls it: without the marks of a heading of the
/// second level. That is the level a section gets that comes without marks, so
/// both name the same one. Any other level is shown as it is written.
pub(in crate::widget) fn heading(section: &str) -> &str {
    section.strip_prefix("## ").unwrap_or(section)
}

/// What the card says of text with characters in it that nobody would see.
/// The old text of a change has to be in the file as it is, so if the file
/// holds such a character already, no proposal can be approved before it is
/// gone from there.
const UNSEEN: &str = "This holds characters that cannot be seen. They are written out here, as in ⟨U+200B⟩, and it cannot be approved from here. Ask Computer to propose it without them, or take them out of the file yourself if they are in it already.";

/// What the card says in the place of text that it has no room left for,
/// and, as long as there is something to approve, what to do about it.
fn no_room(code: &[&str], done: bool) -> String {
    let count: usize = code
        .iter()
        .filter(|side| !side.trim().is_empty())
        .map(|side| side.split('\n').count())
        .sum();
    let what = if count == 1 {
        "one very long line".to_string()
    } else {
        format!("{count} lines")
    };
    if done {
        return format!("Not shown: this card has no room left for {what}.");
    }
    format!(
        "Not shown: this card has no room left for {what}, so this cannot be approved from here. Ask Computer to propose it in smaller parts, or make the change in the file yourself."
    )
}
