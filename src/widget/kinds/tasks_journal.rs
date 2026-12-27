//! `tasks_journal`: the tasks of a journal note beside the dated ones.
//!
//! A tick has to find its task again, in a file or in a list somewhere else,
//! by the text of the task. So a task whose text the card cannot show in full
//! (too long, or with characters that do not show) can be read here and not
//! ticked. If the name of the note is not shown to the letter, nothing in the
//! note is ticked or added from here.

use std::collections::HashMap;

use serde_json::Value;

use super::super::data::{Obj, line, named, some, told, unseen};
use super::super::host::HostAction;
use super::super::limits::{LABEL_CHARS, TEXT_CHARS, TITLE_CHARS};
use super::super::tree::Node;
use super::{Build, Item, more, note, section, shown};

const TASKS: usize = 60;

/// A task of the journal as the card has it.
#[derive(Debug, Clone, PartialEq)]
pub struct JournalTask {
    pub text: String,
    /// As the card shows it behind the task, without `#`.
    pub tag: String,
    pub done: bool,
}

/// The tasks of the journal in the data of a card, at their positions there.
/// Those are among them that the card does not show.
pub fn journal_tasks(data: &Value) -> Vec<JournalTask> {
    let tasks = Obj::of(data).list("journalTasks").iter().map(Obj::of);
    tasks
        .map(|task| JournalTask {
            text: task.text("text").trim().to_string(),
            tag: task.text("tag").trim_start_matches('#').to_string(),
            done: task.flag("done").unwrap_or(false),
        })
        .collect()
}

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    // The note as the data names it. It is shown, and it is all that the
    // actions get: which file that is, is for whoever runs them to decide.
    let (path, writable) = named(&data.text("journalPath"), LABEL_CHARS);
    build.subtitle = some(path.clone());
    let path = some(path);

    // How often each text stands in the note, as far as the data knows.
    let all = data.list("journalTasks");
    let mut twins: HashMap<String, usize> = HashMap::new();
    for task in all {
        let text = Obj::of(task).text("text").trim().to_string();
        *twins.entry(text).or_default() += 1;
    }
    let mut before: HashMap<String, usize> = HashMap::new();

    let (tasks, hidden) = shown(all, TASKS);
    let mut rows = Vec::new();
    for (i, task) in tasks {
        let task = Obj::of(task);
        let source = task.text("text").trim().to_string();
        let count = before.entry(source.clone()).or_default();
        let nth = *count;
        *count += 1;
        let (text, whole) = told(&source, TITLE_CHARS);
        if text.is_empty() {
            continue;
        }
        // A task is one line of the note. The action carries that line and
        // not the one that is shown, so nothing unseen may be in it.
        let findable = whole
            && !source.contains('\n')
            && unseen(&source).is_none()
            && source.chars().count() <= TEXT_CHARS;
        let name = format!("journal.{i}");
        let mut item = Item::titled(text.clone());
        item.meta = some(line(&task.text("tag"), 40)).map(|tag| {
            if tag.starts_with('#') {
                tag
            } else {
                format!("#{tag}")
            }
        });
        let done = task.flag("done").unwrap_or(false);
        if writable && findable {
            item.action = build.host(
                &name,
                HostAction::JournalTick {
                    note: path.clone(),
                    of: twins.get(&source).copied().unwrap_or(1),
                    text: source,
                    nth,
                    index: i,
                },
            );
            item = item.tick(name, done);
        } else {
            item.subtitle = Some(if done { "Done" } else { "Open" }.to_string());
        }
        rows.push(item.node());
    }
    let mut journal = Vec::new();
    if rows.iter().any(|row| row.name().is_some()) {
        journal.push(Node::Count {
            of: "journal".to_string(),
            label: "done".to_string(),
        });
    }
    rows.extend(more(hidden));
    if !rows.is_empty() {
        journal.push(Node::List { children: rows });
    }
    if writable {
        journal.push(Node::Field {
            name: "add".to_string(),
            label: "Quick add to Journal".to_string(),
            value: None,
            action: build.host("add", HostAction::JournalAdd { note: path }),
        });
    } else {
        journal.push(note(
            "The name of this note cannot be shown as it is, so nothing can be ticked or added from here.",
        ));
    }

    let (tasks, hidden) = shown(data.list("datedTasks"), TASKS);
    let mut rows = Vec::new();
    for (i, task) in tasks {
        let task = Obj::of(task);
        let (text, findable) = told(&task.text("text"), TITLE_CHARS);
        if text.is_empty() {
            continue;
        }
        let name = format!("dated.{i}");
        let mut item = Item::titled(text.clone());
        item.meta = some(line(&task.text("due"), 40));
        let done = task.flag("done").unwrap_or(false);
        if findable {
            item.action = build.host(
                &name,
                HostAction::TaskTick {
                    text,
                    id: super::super::data::id(&task.text("id")),
                },
            );
            item = item.tick(name, done);
        } else {
            item.subtitle = Some(if done { "Done" } else { "Open" }.to_string());
        }
        rows.push(item.node());
    }
    let mut dated = Vec::new();
    if rows.iter().any(|row| row.name().is_some()) {
        dated.push(Node::Count {
            of: "dated".to_string(),
            label: "done".to_string(),
        });
    }
    rows.extend(more(hidden));
    if !rows.is_empty() {
        dated.push(Node::List { children: rows });
    }

    let mut panes = vec![section("Vault Daily Note", journal)];
    if !dated.is_empty() {
        panes.push(section("Google Tasks", dated));
    }
    build.push(Node::Grid { children: panes });
}
