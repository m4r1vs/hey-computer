//! `calendar_agenda`: the events of a day, with a briefing and a buffer to
//! ask for.

use super::super::data::{Obj, https, join, line, some};
use super::super::limits::{LABEL_CHARS, SUBTITLE_CHARS, TITLE_CHARS};
use super::super::tree::{Icon, Node, Tone};
use super::{Build, Item, icon_button, main_button, more, note, prompt, quoted, shown, status};

const EVENTS: usize = 30;
const ATTENDEES: usize = 12;

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    build.subtitle = some(line(&data.text("timezone"), LABEL_CHARS));

    let conflict = line(&data.text("conflictNote"), TITLE_CHARS);
    if !conflict.is_empty() {
        let mut item = Item::titled(conflict.clone());
        item.icon = Some(Icon::Warning);
        item.tone = Tone::Warn;
        item.children.push(main_button(
            "resolve",
            "Resolve",
            None,
            prompt(format!(
                "Propose a schedule adjustment to resolve this calendar conflict: {}",
                quoted(&conflict)
            )),
        ));
        build.push(item.node());
    }

    let (events, hidden) = shown(data.list("events"), EVENTS);
    let mut rows = Vec::new();
    for (i, event) in events {
        let event = Obj::of(event);
        let title = line(&event.text("title"), TITLE_CHARS);
        let start = line(&event.text("start"), 20);
        let end = line(&event.text("end"), 20);

        let attendees: Vec<String> = event
            .list("attendees")
            .iter()
            .take(ATTENDEES)
            .map(|who| match who {
                serde_json::Value::String(name) => name.trim().to_string(),
                other => {
                    let who = Obj::of(other);
                    some(who.text("name")).unwrap_or_else(|| who.text("email"))
                }
            })
            .filter(|name| !name.is_empty())
            .collect();
        let place = line(&event.text("location"), LABEL_CHARS);
        let people = line(&attendees.join(", "), SUBTITLE_CHARS / 2);

        let mut item = Item::titled(if title.is_empty() {
            "Untitled event"
        } else {
            title.as_str()
        });
        let when = match (start.as_str(), end.as_str()) {
            ("", "") => String::new(),
            (start, "") => start.to_string(),
            ("", end) => format!("—–{end}"),
            (start, end) => format!("{start}–{end}"),
        };
        item.meta = Some(if when.is_empty() {
            "—".to_string()
        } else {
            when.clone()
        });

        // Whose calendar it is on, and whether it is certain.
        let calendar = if event.text("calendar") == "personal" {
            "Personal"
        } else {
            "Work"
        };
        item.subtitle = join(&[calendar, &place, &people], " · ");
        let certain = line(&event.text("status"), 24).to_lowercase();
        match certain.as_str() {
            "" | "confirmed" => {}
            "cancelled" | "canceled" => item.children.push(status("Cancelled", Tone::Bad)),
            _ => item
                .children
                .push(status(super::capital(&certain), Tone::Warn)),
        }

        let travel = line(&event.text("travelNote"), SUBTITLE_CHARS);
        if !travel.is_empty() {
            item.children.push(note(travel));
        }

        let mut buttons = Vec::new();
        if let Some(url) = https(&event.text("meetUrl")) {
            buttons.push(Node::Button {
                name: format!("event.{i}.meet"),
                label: "Join".to_string(),
                tone: Tone::Neutral,
                icon: Some(Icon::Video),
                action: super::link(url),
            });
        }
        let named = quoted(if title.is_empty() { "meeting" } else { &title });
        buttons.push(icon_button(
            format!("event.{i}.prep"),
            "Prep brief",
            Icon::Note,
            prompt(if when.is_empty() {
                format!("Prepare a concise briefing and talking points for {named}.")
            } else {
                format!(
                    "Prepare a concise briefing and talking points for {named} at {}.",
                    quoted(&when)
                )
            }),
        ));
        let after = some(end.clone())
            .or_else(|| some(start.clone()))
            .map_or("at its end time".to_string(), |at| {
                format!("at {}", quoted(&at))
            });
        buttons.push(icon_button(
            format!("event.{i}.buffer"),
            "Add buffer",
            Icon::Clock,
            prompt(format!(
                "Add a 15-minute transition buffer after {named} {after} and check for conflicts."
            )),
        ));
        item.children.push(Node::Row { children: buttons });
        rows.push(item.node());
    }
    rows.extend(more(hidden));
    if !rows.is_empty() {
        build.push(Node::List { children: rows });
    }
}
