//! Tasks of a journal note, ticked and added from a card.
//!
//! A card names its note in its data, which nobody has checked. So a note is
//! one that stands in the vault: a relative path without `..` and without
//! hidden parts, or a date, which is the note of that day. A card that names
//! none means today's. What the path leads to, links included, has to be in
//! the vault too.
//!
//! A task is found by its text and by nothing less. A line that only holds
//! the text, or that differs in its letters' case, is another task. If the
//! note does not have exactly as many lines with the text as the card has,
//! the two no longer agree, and nothing is ticked. Equal tasks are told apart
//! by their order alone, so for them the rest of the card has to agree too.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::store;
use crate::viewer_core::actions::{atomic_write_preserving_mode, insert_journal_task_prepend};
use crate::widget::JournalTask as Row;

/// Whether `text` of the note is the task that the card has as `row`.
fn is_task(row: &Row, text: &str) -> bool {
    let with_tag = || {
        let rest = text.strip_prefix(row.text.as_str())?;
        rest.strip_prefix(" #")
    };
    text == row.text || (!row.tag.is_empty() && with_tag() == Some(row.tag.as_str()))
}

/// A task as the note has it.
struct Line<'a> {
    /// Where its mark stands in the note.
    mark: usize,
    done: bool,
    text: &'a str,
}

/// The note that `named` means, in the form of the vault.
fn relative(named: Option<&str>) -> Result<PathBuf> {
    let is_day = |text: &str| {
        text.len() == 10
            && text.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 => b == b'-',
                _ => b.is_ascii_digit(),
            })
    };
    let Some(named) = named.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(PathBuf::from(format!(
            "Journal/{}.md",
            store::local_today_ymd()
        )));
    };
    if is_day(named) {
        return Ok(PathBuf::from(format!("Journal/{named}.md")));
    }
    if !crate::widget::is_note(named) {
        bail!("the card names no note of the vault");
    }
    Ok(PathBuf::from(named))
}

/// Where the note is, and the name to call it by.
fn locate(vault: &Path, named: Option<&str>) -> Result<(PathBuf, String)> {
    if vault.as_os_str().is_empty() {
        bail!("no vault is set up here (`instructions.vault`)");
    }
    let vault = std::fs::canonicalize(vault).context("the vault cannot be found")?;
    let relative = relative(named)?;
    let name = relative.display().to_string();
    // The note itself may not be there yet, but its folder decides.
    let path = vault.join(&relative);
    let folder = path.parent().unwrap_or(&vault);
    let real = std::fs::canonicalize(folder)
        .with_context(|| format!("the folder of {name} is not in the vault"))?
        .join(path.file_name().unwrap_or_default());
    let real = std::fs::canonicalize(&real).unwrap_or(real);
    if !real.starts_with(&vault) {
        bail!("{name} leads out of the vault");
    }
    Ok((real, name))
}

/// A line that is a task: where its mark stands in the line, whether it is
/// ticked, and its text.
fn task(line: &str) -> Option<(usize, bool, &str)> {
    let body = line.trim_start();
    let rest = ["- [", "* [", "+ ["]
        .iter()
        .find_map(|m| body.strip_prefix(m))?;
    let at = line.len() - rest.len();
    let done = match rest.as_bytes().first()? {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    let text = rest.get(1..)?.strip_prefix(']')?;
    text.starts_with([' ', '\t'])
        .then(|| (at, done, text.trim()))
}

/// The tasks of a note in its order.
fn tasks(content: &str) -> Vec<Line<'_>> {
    let mut start = 0;
    let mut found = Vec::new();
    for line in content.split_inclusive('\n') {
        if let Some((at, done, text)) = task(line) {
            let mark = start + at;
            found.push(Line { mark, done, text });
        }
        start += line.len();
    }
    found
}

/// Which task of the note each row of the card is, as far as the note has as
/// many of its text as the card. The n-th there is the n-th here.
fn places(rows: &[Row], note: &[Line<'_>]) -> Vec<Option<usize>> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let same = |rows: &[Row]| rows.iter().filter(|r| r.text == row.text).count();
            let there: Vec<usize> = (0..note.len())
                .filter(|&n| is_task(row, note[n].text))
                .collect();
            (there.len() == same(rows)).then(|| there[same(&rows[..i])])
        })
        .collect()
}

/// Ticks the row at `index` or takes its tick back, and says what the note is
/// called. Nothing is written if it is so already.
pub(super) fn tick(
    vault: &Path,
    note: Option<&str>,
    rows: &[Row],
    index: usize,
    done: bool,
) -> Result<String> {
    let (path, name) = locate(vault, note)?;
    let content =
        std::fs::read_to_string(&path).with_context(|| format!("{name} cannot be read"))?;
    let row = rows.get(index).context("the card has no such task")?;
    let twins = |other: &&Row| other.text == row.text;
    let note = tasks(&content);
    let places = places(rows, &note);
    let Some(place) = places[index] else {
        bail!(
            "{name} has {} tasks with this text and the card has {}, so none was changed",
            note.iter().filter(|line| is_task(row, line.text)).count(),
            rows.iter().filter(twins).count()
        );
    };
    if rows.iter().filter(twins).count() > 1 {
        let in_order = places.iter().flatten().is_sorted();
        let agree = rows.iter().zip(&places).all(|(other, place)| {
            other.text != row.text || place.is_some_and(|at| note[at].done == other.done)
        });
        if !in_order || !agree {
            bail!(
                "{name} has this task more than once, and it is not clear which of them the card means, so none was changed"
            );
        }
    }
    let Line {
        mark, done: ticked, ..
    } = note[place];
    if ticked != done {
        // Every other byte of the note stays.
        let mut changed = content;
        changed.replace_range(mark..=mark, if done { "x" } else { " " });
        atomic_write_preserving_mode(&path, changed.as_bytes(), None)?;
    }
    Ok(name)
}

/// Where the card shows a task that is new in the note at `new`: before the
/// first of its rows that the note has behind it. `places` are those of the
/// note without it.
fn place_on_card(text: &str, new: usize, rows: &[Row], places: &[Option<usize>]) -> usize {
    let at = places
        .iter()
        .position(|place| place.is_some_and(|place| place >= new))
        .unwrap_or(rows.len());
    // Behind every equal one that the note has before it, whatever the order
    // of the others.
    let last_before = rows
        .iter()
        .zip(places)
        .rposition(|(row, place)| row.text == text && place.is_some_and(|place| place < new));
    last_before.map_or(at, |last| at.max(last + 1))
}

/// Adds `text` as an open task where the note keeps them. Returns what the
/// note is called, and where among `rows` the task is then.
pub(super) fn add(
    vault: &Path,
    note: Option<&str>,
    text: &str,
    rows: &[Row],
) -> Result<(String, usize)> {
    let text = text.trim();
    if text.is_empty() {
        bail!("the task is empty");
    }
    let (path, name) = locate(vault, note)?;
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        // Only the note of today is made, as the editor would.
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && relative(None).is_ok_and(|today| today == Path::new(&name)) =>
        {
            String::new()
        }
        Err(e) => return Err(e).with_context(|| format!("{name} cannot be read")),
    };
    let updated = insert_journal_task_prepend(&content, &format!("- [ ] {text}"));
    atomic_write_preserving_mode(&path, updated.as_bytes(), None)?;
    let (before, after) = (tasks(&content), tasks(&updated));
    // Which of several equal ones that stand together is the new one cannot
    // be seen in the note either.
    let new = before
        .iter()
        .zip(&after)
        .position(|(a, b)| (a.done, a.text) != (b.done, b.text))
        .unwrap_or(before.len());
    let at = place_on_card(text, new, rows, &places(rows, &before));
    Ok((name, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hc-card-journal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Journal")).unwrap();
        dir
    }

    fn row(text: &str, tag: &str, done: bool) -> Row {
        Row {
            text: text.to_string(),
            tag: tag.to_string(),
            done,
        }
    }

    fn one(text: &str) -> [Row; 1] {
        [row(text, "", false)]
    }

    #[test]
    fn a_tick_changes_one_mark_in_the_note_that_the_card_names() {
        let dir = vault("tick");
        let note = dir.join("Journal/2026-12-20.md");
        let text = "---\r\na: 1\r\n---\r\n- [ ] Buy milk\r\n\t* [x] Call Mum #family\r\n- [ ] Buy milk and eggs\r\n";
        std::fs::write(&note, text).unwrap();
        for named in ["2026-12-20", "Journal/2026-12-20.md"] {
            let name = tick(&dir, Some(named), &one("Buy milk"), 0, true).unwrap();
            assert_eq!(name, "Journal/2026-12-20.md");
            assert_eq!(
                std::fs::read_to_string(&note).unwrap(),
                text.replacen("- [ ] Buy milk\r", "- [x] Buy milk\r", 1)
            );
        }
        let tagged = [row("Call Mum", "family", true)];
        tick(&dir, Some("2026-12-20"), &tagged, 0, false).unwrap();
        assert!(
            std::fs::read_to_string(&note)
                .unwrap()
                .contains("\t* [ ] Call Mum #family\r\n")
        );
        // Without the tag, with other letters, or as a part it is another task.
        for other in ["Call Mum", "buy milk", "eggs"] {
            assert!(
                tick(&dir, Some("2026-12-20"), &one(other), 0, true).is_err(),
                "{other}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn twins_are_told_apart_and_a_note_with_other_twins_is_left_alone() {
        let dir = vault("twins");
        let note = dir.join("Journal/2026-12-20.md");
        let text = "- [ ] Water plants\n- [ ] Water plants\n";
        std::fs::write(&note, text).unwrap();
        assert!(tick(&dir, Some("2026-12-20"), &one("Water plants"), 0, true).is_err());
        assert_eq!(std::fs::read_to_string(&note).unwrap(), text);
        let both = [
            row("Water plants", "", false),
            row("Water plants", "", false),
        ];
        tick(&dir, Some("2026-12-20"), &both, 1, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&note).unwrap(),
            "- [ ] Water plants\n- [x] Water plants\n"
        );
        // A card that has other ticks than the note, or another order, does
        // not say which of the two it means.
        let text = "- [ ] Water plants\n- [ ] Buy milk\n- [x] Water plants\n";
        std::fs::write(&note, text).unwrap();
        let (open, milk) = (row("Water plants", "", false), row("Buy milk", "", false));
        let ticked = row("Water plants", "", true);
        for rows in [
            [open.clone(), milk.clone(), open.clone()],
            [ticked.clone(), milk.clone(), open.clone()],
            [milk.clone(), open.clone(), ticked.clone()],
        ] {
            let at = rows.iter().position(|r| r.text == open.text).unwrap();
            assert!(tick(&dir, Some("2026-12-20"), &rows, at, true).is_err());
            assert_eq!(std::fs::read_to_string(&note).unwrap(), text);
        }
        tick(&dir, Some("2026-12-20"), &[open, milk, ticked], 0, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_task_stands_on_the_card_where_it_stands_in_the_note() {
        let dir = vault("place");
        let note = dir.join("Journal/2026-12-20.md");
        let day = Some("2026-12-20");
        let text = "## Work\n- [x] Water plants\n\n## Personal\n- [ ] Buy milk\n- [ ] Call Mum\n";
        std::fs::write(&note, text).unwrap();
        let mut rows = vec![
            row("Not in the note", "", false),
            row("Water plants", "", true),
            row("Buy milk", "", false),
            row("Call Mum", "", false),
        ];
        // It goes under Personal, behind its twin and before the others.
        let (_, at) = add(&dir, day, "Water plants", &rows).unwrap();
        assert_eq!(at, 2);
        rows.insert(at, row("Water plants", "", false));
        tick(&dir, day, &rows, at, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&note).unwrap(),
            text.replace("## Personal\n", "## Personal\n- [x] Water plants\n")
        );
        // A card that has the note in another order keeps equal ones in turn.
        let turned = [row("Buy milk", "", false), row("Water plants", "", true)];
        std::fs::write(&note, text).unwrap();
        assert_eq!(add(&dir, day, "Water plants", &turned).unwrap().1, 2);
        // And one that shows none of the note has it at the end.
        assert_eq!(add(&dir, day, "Read", &one("Elsewhere")).unwrap().1, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_note_outside_the_vault_is_touched() {
        let dir = vault("outside");
        let outside = vault("elsewhere");
        std::fs::write(outside.join("x.md"), "- [ ] A\n").unwrap();
        std::fs::create_dir_all(dir.join(".obsidian")).unwrap();
        std::fs::write(dir.join(".obsidian/x.md"), "- [ ] A\n").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.join("x.md"), dir.join("Journal/x.md")).unwrap();
        let absolute = outside.join("x.md").display().to_string();
        for named in [
            "../x.md",
            "Journal/../../x.md",
            ".obsidian/x.md",
            "link/x.md",
            "Journal/x.md",
            "Journal/x",
            &absolute,
        ] {
            assert!(
                tick(&dir, Some(named), &one("A"), 0, true).is_err(),
                "{named}"
            );
            assert!(add(&dir, Some(named), "B", &[]).is_err(), "{named}");
        }
        assert!(tick(Path::new(""), None, &one("A"), 0, true).is_err());
        assert_eq!(
            std::fs::read_to_string(outside.join("x.md")).unwrap(),
            "- [ ] A\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn a_new_task_makes_only_the_note_of_today() {
        let dir = vault("add");
        assert!(add(&dir, Some("2020-01-01"), "Buy milk", &[]).is_err());
        assert!(add(&dir, None, "  ", &[]).is_err());
        let (name, _) = add(&dir, None, "Buy milk", &[]).unwrap();
        let note = std::fs::read_to_string(dir.join(&name)).unwrap();
        assert!(note.contains("- [ ] Buy milk\n"), "{note}");
        tick(&dir, None, &one("Buy milk"), 0, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
