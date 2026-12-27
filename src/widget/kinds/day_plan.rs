//! `day_plan`: what the day could hold, to be ticked and then confirmed.
//!
//! Confirming starts a turn that enacts the plan, so the plan it gets is put
//! together here, from the rows and the words that the card shows. The ticks
//! come with the request: `picks` says which flag of the plan each sets.
//!
//! Some of a row says which thing or which time is meant: what a task points
//! at and where it comes from and goes to, when a block starts and ends,
//! who is to be answered and where, the date of the plan. Where the card
//! cannot show all of one of these ([`told`]), the row is shown and is no
//! part of the plan, and no message is drafted for it. The file of the daily
//! note has to be shown to the letter ([`named`]). What only describes (a
//! title, a remark, a quote) goes into the plan as it is shown.
//!
//! A card whose data says `"status": "activated"` is done. Its ticks stay to
//! be read, the confirmation is gone, and a message can still be drafted,
//! because a draft sends nothing.

use serde_json::{Value, json};

use super::super::data::{self, Obj, join, line, named, para, some, told};
use super::super::host::HostAction;
use super::super::limits::{LABEL_CHARS, SUBTITLE_CHARS, TEXT_CHARS, TITLE_CHARS};
use super::super::tree::{Action, CardState, Icon, Node, TextRole, Tone};
use super::{Build, Item, button, icon_button, main_button, more, note, section, shown, status};

const NUDGES: usize = 20;
const TASKS: usize = 30;
const SUBTASKS: usize = 12;
const BLOCKS: usize = 30;
const CHECKINS: usize = 12;

const GROUP: &str = "day_plan";

/// What the composer shows while it waits for changes to the plan.
const ITERATE_HINT: &str = "Adjust blocks, tasks, or check-ins…";

/// Reads the fields of a row that say which thing or which time is meant,
/// and remembers whether each is shown in full.
struct Exact(bool);

impl Exact {
    fn line(&mut self, text: &str, max: usize) -> String {
        let (shown, whole) = told(text, max);
        self.0 &= whole;
        shown
    }
}

const INEXACT: &str =
    "Something that this row names cannot be shown in full, so the row is not part of the plan.";

/// Whether a plan says of itself that it was enacted.
pub fn is_activated(data: Obj<'_>) -> bool {
    data.text("status").eq_ignore_ascii_case("activated")
}

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    let (date, dated) = told(&data.text("date"), LABEL_CHARS);
    if !dated {
        build.push(note(
            "The date of this plan cannot be shown in full, so nothing can be confirmed or drafted from here.",
        ));
    }
    // Why a row is no part of the plan, unless the date has said it already.
    let inexact = || dated.then(|| note(INEXACT));
    let day_off = matches!(
        data.text("mode").to_lowercase().as_str(),
        "day_off" | "day-off" | "dayoff"
    );
    let detail = line(&data.text("modeDetail"), LABEL_CHARS);
    build.subtitle = join(
        &[&date, if day_off { "Day Off" } else { "Workday" }, &detail],
        " · ",
    );
    if is_activated(data) {
        build.state = CardState::Done;
    }

    let thread = para(&data.text("roterFaden"), TEXT_CHARS);
    if !thread.is_empty() {
        // The one thing of the plan that is more than a list.
        let mut item = Item::titled("Roter Faden");
        item.tone = Tone::Accent;
        item.children.push(Node::Text {
            text: thread.clone(),
            role: TextRole::Lead,
            tone: Tone::Neutral,
        });
        build.push(item.node());
    }

    // Name of an item, and the flag of the plan that its tick sets.
    let mut picks: Vec<(String, String)> = Vec::new();

    let (listed, hidden) = shown(data.list("tasks"), TASKS);
    let mut task_rows = Vec::new();
    let mut tasks = Vec::new();
    for (i, task) in listed {
        let task = Obj::of(task);
        let title = line(&task.text("title"), TITLE_CHARS);
        if title.is_empty() {
            continue;
        }
        let mut exact = Exact(dated);
        let reference = exact.line(&task.text("ref"), LABEL_CHARS);
        let source = exact.line(&task.text("source"), 40);
        let destination = exact.line(&task.text("destination"), 40);
        let due = exact.line(&task.text("due"), 40);
        // Only what the row's weight shows of it.
        let priority = match task.text("priority").to_lowercase().as_str() {
            "urgent" => "urgent",
            "high" => "high",
            "low" => "low",
            _ => "medium",
        };
        let selected = task.flag("selected").unwrap_or(true);
        let listed = task.list("subtasks");
        let subtasks: Vec<String> = listed
            .iter()
            .take(SUBTASKS)
            .filter_map(|subtask| some(line(subtask.as_str().unwrap_or(""), TITLE_CHARS)))
            .collect();

        let name = format!("task.{i}");
        let mut item = Item::titled(title.clone());
        item.meta = some(reference.clone());
        match priority {
            "urgent" => item.children.push(status("Urgent", Tone::Bad)),
            "high" => item.children.push(status("High priority", Tone::Warn)),
            _ => {}
        }
        let to = some(destination.clone())
            .map(|to| format!("→ {to}"))
            .unwrap_or_default();
        let by = some(due.clone())
            .map(|due| format!("due {due}"))
            .unwrap_or_default();
        item.subtitle = join(&[source_label(&source), &to, &by], " · ");
        if !subtasks.is_empty() {
            let mut rows: Vec<Node> = subtasks
                .iter()
                .map(|subtask| Item::titled(subtask.clone()).node())
                .collect();
            rows.extend(more(listed.len().saturating_sub(SUBTASKS)));
            item.children.push(Node::List { children: rows });
        }
        if !exact.0 {
            item.children.extend(inexact());
            task_rows.push(item.node());
            continue;
        }
        item = item.tick(name.clone(), selected);
        picks.push((name, format!("/tasks/{}/selected", tasks.len())));
        tasks.push(json!({
            "id": row_id(task, "t", i),
            "title": title,
            "source": opt(source),
            "ref": opt(reference),
            "priority": priority,
            "destination": opt(destination),
            "due": opt(due),
            "selected": selected,
            "subtasks": subtasks,
        }));
        task_rows.push(item.node());
    }
    let hidden_tasks = hidden;

    let (listed, hidden_blocks) = shown(data.list("calendarBlocks"), BLOCKS);
    let mut block_rows = Vec::new();
    let mut blocks = Vec::new();
    for (i, block) in listed {
        let block = Obj::of(block);
        let mut exact = Exact(dated);
        // A time may be written out with its date and its zone.
        let start = exact.line(&block.text("start"), 40);
        let end = exact.line(&block.text("end"), 40);
        let title =
            some(line(&block.text("title"), TITLE_CHARS)).unwrap_or("Focus Block".to_string());
        let calendar = match block.text("calendar").to_lowercase().as_str() {
            "personal" => "personal",
            "" if day_off => "personal",
            _ => "work",
        };
        let transparency = match block.text("transparency").to_lowercase().as_str() {
            "opaque" => "opaque",
            "transparent" => "transparent",
            "" if calendar == "work" => "opaque",
            _ => "",
        };
        // With the calendar before it, it still has to fit a subtitle.
        let remark = line(&block.text("note"), SUBTITLE_CHARS - 40);
        let selected = block.flag("selected").unwrap_or(true);

        let name = format!("block.{i}");
        let mut item = Item::titled(title.clone());
        item.meta = Some(match (start.as_str(), end.as_str()) {
            ("", "") => "—".to_string(),
            (start, "") => start.to_string(),
            ("", end) => format!("—–{end}"),
            (start, end) => format!("{start}–{end}"),
        });
        let on = match transparency {
            "opaque" => format!("{} · busy", super::capital(calendar)),
            "transparent" => format!("{} · free", super::capital(calendar)),
            _ => super::capital(calendar),
        };
        item.subtitle = join(&[&on, &remark], " · ");
        if !exact.0 {
            item.children.extend(inexact());
            block_rows.push(item.node());
            continue;
        }
        item = item.tick(name.clone(), selected);
        picks.push((name, format!("/calendarBlocks/{}/selected", blocks.len())));
        blocks.push(json!({
            "id": row_id(block, "b", i),
            "start": start,
            "end": end,
            "title": title,
            "calendar": calendar,
            "transparency": opt(transparency.to_string()),
            "taskRef": data::id(&block.text("taskRef")),
            "note": opt(remark),
            "selected": selected,
        }));
        block_rows.push(item.node());
    }

    let mut setup_rows = Vec::new();
    let mut daily_note = Value::Null;
    let daily = data.obj("dailyNote");
    if daily.is_some() {
        let (mut path, findable) = named(&daily.text("path"), TITLE_CHARS);
        if findable && !data::is_note(&path) {
            // Then it is the note of the plan's day, as for a plan that names
            // none, and the card shows no other.
            path.clear();
        }
        let write_plan = daily.flag("writeDayPlan").unwrap_or(true);
        let sync_todos = daily.flag("syncTodos").unwrap_or(true);
        let enabled = daily.flag("enabled").unwrap_or(true);
        let label = match (write_plan, sync_todos) {
            (true, true) => "Write the day plan and sync open tasks",
            (true, false) => "Write the day plan",
            (false, true) => "Sync open tasks",
            (false, false) => "Update daily note",
        };
        let mut item = Item::titled(label);
        item.subtitle = some(path.clone());
        if !findable {
            // A file is written under this name, so it is that name or none.
            item.children.push(note(
                "The name of this note cannot be shown as it is, so the note is not part of the plan.",
            ));
        } else if dated {
            item = item.tick("note", enabled);
            picks.push(("note".to_string(), "/dailyNote/enabled".to_string()));
            daily_note = json!({
                "enabled": enabled,
                "path": opt(path),
                "writeDayPlan": write_plan,
                "syncTodos": sync_todos,
            });
        }
        setup_rows.push(item.node());
    }
    let mut pre_daily = Value::Null;
    let sync = data.obj("preDailySync");
    if sync.is_some() && !day_off {
        let label = some(line(&sync.text("label"), TITLE_CHARS))
            .unwrap_or("Anchor StandUp brief on this Roter Faden".to_string());
        let enabled = sync.flag("enabled").unwrap_or(true);
        let mut item = Item::titled(label.clone());
        item.meta = Some("pre-daily".to_string());
        if dated {
            item = item.tick("sync", enabled);
            picks.push(("sync".to_string(), "/preDailySync/enabled".to_string()));
            pre_daily = json!({ "enabled": enabled, "label": label });
        }
        setup_rows.push(item.node());
    }
    let (listed, hidden_checkins) = shown(data.list("checkins"), CHECKINS);
    let mut checkins = Vec::new();
    let mut any_checkin = false;
    for (i, checkin) in listed {
        let checkin = Obj::of(checkin);
        let mut exact = Exact(dated);
        let time = exact.line(&checkin.text("time"), 40);
        let label =
            some(line(&checkin.text("label"), TITLE_CHARS)).unwrap_or("Check-in".to_string());
        let reason = line(&checkin.text("reason"), SUBTITLE_CHARS);
        let selected = checkin.flag("selected").unwrap_or(true);
        let name = format!("checkin.{i}");
        let mut item = Item::titled(label.clone());
        item.meta = some(time.clone());
        item.subtitle = some(reason.clone());
        if !exact.0 {
            item.children.extend(inexact());
            setup_rows.push(item.node());
            continue;
        }
        item = item.tick(name.clone(), selected);
        picks.push((name, format!("/checkins/{}/selected", checkins.len())));
        checkins.push(json!({
            "id": row_id(checkin, "c", i),
            "time": time,
            "label": label,
            "reason": opt(reason),
            "selected": selected,
        }));
        setup_rows.push(item.node());
        any_checkin = true;
    }
    setup_rows.extend(more(hidden_checkins));

    // Without anything to enact the card only lists whom to answer.
    let activatable = !tasks.is_empty()
        || !blocks.is_empty()
        || !daily_note.is_null()
        || !pre_daily.is_null()
        || any_checkin;

    let (listed, hidden_nudges) = shown(data.list("replyNudges"), NUDGES);
    let mut nudge_rows = Vec::new();
    let mut nudges = Vec::new();
    for (i, nudge) in listed {
        let nudge = Obj::of(nudge);
        let mut exact = Exact(dated);
        let channel = exact.line(&nudge.text("channel"), 40);
        let sender =
            some(exact.line(&nudge.text("sender"), LABEL_CHARS)).unwrap_or("Contact".to_string());
        let location = exact.line(&nudge.text("location"), TITLE_CHARS);
        let age = line(&nudge.text("age"), 40);
        let (kind, kind_label, kind_tone) = nudge_kind(&nudge.text("kind"));
        let summary = line(&nudge.text("summary"), SUBTITLE_CHARS);
        let quote = para(&nudge.text("quote"), SUBTITLE_CHARS);
        let selected = nudge.flag("selected").unwrap_or(true);
        let (channel_label, mail) = channel_label(&channel);

        let name = format!("nudge.{i}");
        let mut item = Item::titled(sender.clone());
        item.meta = join(&[channel_label, &age], " · ");
        item.subtitle = some(summary.clone());
        // What needs an answer soon stands out, the other kinds are a remark.
        let calm = kind_tone == Tone::Neutral;
        if !calm {
            item.children.push(status(kind_label, kind_tone));
        }
        item.children
            .extend(join(&[&location, if calm { kind_label } else { "" }], " · ").map(note));
        if !quote.is_empty() {
            item.children.push(Node::Text {
                text: quote.clone(),
                role: TextRole::Quote,
                tone: Tone::Neutral,
            });
        }
        let draft = json!({
            "date": opt(date.clone()),
            "id": row_id(nudge, "r", i),
            "channel": channel,
            "sender": sender,
            "location": opt(location),
            "age": opt(age),
            "kind": kind,
            "summary": summary,
            "quote": opt(quote),
        });
        if !exact.0 {
            item.children.extend(inexact());
            nudge_rows.push(item.node());
            continue;
        }
        let draft_name = format!("{name}.draft");
        let action = build.host(
            &draft_name,
            HostAction::PlanDraft {
                nudge: draft.clone(),
            },
        );
        item.children.push(icon_button(
            draft_name,
            if matches!(kind, "outreach" | "follow_up") {
                "Draft message"
            } else {
                "Draft reply"
            },
            if mail { Icon::Mail } else { Icon::Chat },
            action,
        ));
        if activatable {
            item = item.tick(name.clone(), selected);
            picks.push((name, format!("/replyNudges/{}/selected", nudges.len())));
        }
        let mut nudge = draft;
        if let Some(map) = nudge.as_object_mut() {
            map.remove("date");
            map.insert("selected".to_string(), Value::Bool(selected));
        }
        nudges.push(nudge);
        nudge_rows.push(item.node());
    }

    let counted = |of: &str, label: &str, mut rows: Vec<Node>, hidden: usize| {
        let mut children = Vec::new();
        if rows.iter().any(|row| row.name().is_some()) {
            children.push(Node::Count {
                of: of.to_string(),
                label: label.to_string(),
            });
        }
        rows.extend(more(hidden));
        children.push(Node::List { children: rows });
        children
    };
    if !nudge_rows.is_empty() {
        let children = if activatable {
            counted("nudge", "replies", nudge_rows, hidden_nudges)
        } else {
            nudge_rows.extend(more(hidden_nudges));
            vec![Node::List {
                children: nudge_rows,
            }]
        };
        build.push(section("Replies", children));
    }
    if !task_rows.is_empty() {
        build.push(section(
            "Priorities",
            counted("task", "tasks", task_rows, hidden_tasks),
        ));
    }
    if !block_rows.is_empty() {
        build.push(section(
            "Calendar blocks",
            counted("block", "blocks", block_rows, hidden_blocks),
        ));
    }
    if !setup_rows.is_empty() {
        let mut children = Vec::new();
        if any_checkin {
            children.push(Node::Count {
                of: "checkin".to_string(),
                label: "check-ins".to_string(),
            });
        }
        children.push(Node::List {
            children: setup_rows,
        });
        build.push(section("Setup and check-ins", children));
    }

    if !activatable {
        return;
    }
    build.group = Some(GROUP.to_string());
    if build.done() {
        return;
    }
    if hidden_tasks + hidden_blocks + hidden_checkins + hidden_nudges > 0 {
        build.push(note("Only what is shown here is activated."));
    }
    let plan = json!({
        "date": opt(date),
        "mode": if day_off { "day_off" } else { "workday" },
        "modeDetail": opt(detail),
        "roterFaden": thread,
        "replyNudges": nudges,
        "tasks": tasks,
        "calendarBlocks": blocks,
        "dailyNote": daily_note,
        "preDailySync": pre_daily,
        "checkins": checkins,
    });
    let confirm = build.host("confirm", HostAction::PlanConfirm { plan, picks });
    build.push(Node::Row {
        children: vec![
            main_button("confirm", "Activate plan", Some(Icon::Check), confirm),
            button(
                "iterate",
                "Adjust in chat",
                Some(Action::Compose {
                    text: String::new(),
                    hint: Some(ITERATE_HINT.to_string()),
                }),
            ),
        ],
    });
}

/// The id the data gives a row, or the one the card gave such rows before:
/// a letter and the row's number.
fn row_id(row: Obj<'_>, letter: &str, index: usize) -> String {
    data::id(&row.text("id")).unwrap_or_else(|| format!("{letter}{}", index + 1))
}

fn opt(text: String) -> Value {
    some(text).map_or(Value::Null, Value::String)
}

/// How the channel is called on the card, and whether it is mail.
fn channel_label(channel: &str) -> (&str, bool) {
    match channel.to_lowercase().as_str() {
        "whatsapp" | "wa" => ("WhatsApp", false),
        "signal" => ("Signal", false),
        "gmail" => ("Gmail", true),
        "mail" | "email" => ("Mail", true),
        "slack" => ("Slack", false),
        "" => ("Message", false),
        _ => (channel, false),
    }
}

/// The kind as the turns that follow know it, its label and its weight.
fn nudge_kind(raw: &str) -> (&'static str, &'static str, Tone) {
    match raw.to_lowercase().as_str() {
        "promised_followup" | "promised-followup" | "promised" | "open_loop" => {
            ("promised_followup", "Promised follow-up", Tone::Warn)
        }
        "follow_up" | "followup" | "follow-up" => ("follow_up", "Follow up", Tone::Neutral),
        "outreach" | "check_in" | "check-in" | "proactive" => {
            ("outreach", "Reach out", Tone::Neutral)
        }
        "urgent" => ("urgent", "Urgent", Tone::Bad),
        _ => ("unanswered", "Unanswered", Tone::Neutral),
    }
}

fn source_label(source: &str) -> &str {
    match source.to_lowercase().as_str() {
        "gitlab" => "GitLab",
        "linear" => "Linear",
        "vault" | "obsidian" => "Vault",
        "gtasks" | "google_tasks" | "google-tasks" => "GTasks",
        "personal" => "Personal",
        _ => source,
    }
}
