//! `transit_board`: departures from one place to another.

use super::super::data::{Obj, join, line, some};
use super::super::limits::{LABEL_CHARS, SUBTITLE_CHARS, TEXT_CHARS};
use super::super::tree::{Icon, Node, Tone};
use super::{Build, Item, button, icon_button, more, prompt, quoted, shown, status, text};

const ROUTES: usize = 20;
const STOPS: usize = 40;

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    let origin = line(&data.text("origin"), LABEL_CHARS);
    let destination = line(&data.text("destination"), LABEL_CHARS);
    let updated = line(&data.text("updatedAt"), 40);
    let way = if origin.is_empty() || destination.is_empty() {
        String::new()
    } else {
        format!("{origin} → {destination}")
    };
    let updated = some(updated)
        .map(|at| format!("Updated {at}"))
        .unwrap_or_default();
    build.subtitle = join(&[&way, &updated], " · ");
    // Only with both ends is "from … to …" a sentence.
    let from_to = if way.is_empty() {
        String::new()
    } else {
        format!(" from {} to {}", quoted(&origin), quoted(&destination))
    };

    let (routes, hidden) = shown(data.list("routes"), ROUTES);
    let mut rows = Vec::new();
    for (i, route) in routes {
        let route = Obj::of(route);
        let line_name = line(&route.text("line"), 24);
        let departure = line(&route.text("departure"), 20);
        let arrival = line(&route.text("arrival"), 20);
        let duration = line(&route.text("duration"), 24);

        let mut title = if departure.is_empty() {
            "—".to_string()
        } else {
            departure.clone()
        };
        if !arrival.is_empty() {
            title.push_str(&format!(" → {arrival}"));
        }
        let mut item = Item::titled(title);
        item.icon = Some(if rail(&route.text("category"), &line_name) {
            Icon::Train
        } else {
            Icon::Bus
        });

        let direction = some(line(&route.text("direction"), LABEL_CHARS))
            .map(|to| format!("→ {to}"))
            .unwrap_or_default();
        let on = join(&[&line_name, &direction], " ").unwrap_or_default();
        let remark = line(&route.text("statusNote"), SUBTITLE_CHARS / 2);
        item.subtitle = join(&[&on, &duration, &remark], " · ");
        item.meta = some(platform(&line(&route.text("platform"), 24)));

        let delay = route.int("delayMins").unwrap_or(0).clamp(-999, 9_999);
        item.children.push(match delay {
            i64::MIN..=-1 => status(format!("{} min early", -delay), Tone::Good),
            0 => status("On time", Tone::Good),
            1..=3 => status(format!("{delay} min late"), Tone::Warn),
            _ => status(format!("{delay} min late"), Tone::Bad),
        });

        let stops: Vec<String> = route
            .list("stops")
            .iter()
            .take(STOPS)
            .map(|stop| match stop {
                serde_json::Value::String(name) => line(name, LABEL_CHARS),
                other => {
                    let stop = Obj::of(other);
                    let time = line(&stop.text("time"), 20);
                    let name = line(&stop.text("name"), LABEL_CHARS);
                    join(&[&time, &name], " ").unwrap_or_default()
                }
            })
            .filter(|stop| !stop.is_empty())
            .collect();
        if !stops.is_empty() {
            let left_out = route.list("stops").len().saturating_sub(STOPS);
            let mut all = stops.join(" · ");
            if left_out > 0 {
                all.push_str(&format!(" · +{left_out} more"));
            }
            item.children.push(Node::Disclosure {
                title: format!("{} stops", stops.len() + left_out),
                open: false,
                children: vec![text(super::super::data::para(&all, TEXT_CHARS))],
            });
        }

        let what = if line_name.is_empty() {
            "train".to_string()
        } else {
            quoted(&line_name)
        };
        item.children.push(icon_button(
            format!("route.{i}.remind"),
            "Remind me",
            Icon::Clock,
            prompt(if departure.is_empty() {
                format!(
                    "Schedule a timed reminder 10 minutes before the {what} departure{from_to}."
                )
            } else {
                format!(
                    "Schedule a timed reminder 10 minutes before the {} {what} departure{from_to}.",
                    quoted(&departure)
                )
            }),
        ));
        rows.push(item.node());
    }
    rows.extend(more(hidden));
    if !rows.is_empty() {
        build.push(Node::List { children: rows });
    }

    let refresh = if way.is_empty() {
        "Refresh these live transit departures and display an updated transit_board widget."
            .to_string()
    } else {
        format!(
            "Refresh live transit departures{from_to} and display an updated transit_board widget."
        )
    };
    build.push(button("refresh", "Refresh", prompt(refresh)));
}

/// Whether the line runs on rails, from its category or else from its name.
fn rail(category: &str, line_name: &str) -> bool {
    let category = category.to_uppercase();
    if matches!(category.as_str(), "U" | "S" | "ICE" | "REGIO") {
        return true;
    }
    let name = line_name.to_uppercase();
    ["ICE", "IC", "U", "S", "RE", "RB"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn platform(raw: &str) -> String {
    let lower = raw.to_lowercase();
    let named = ["pl.", "gl.", "platform", "gleis", "track"]
        .iter()
        .any(|word| lower.starts_with(word));
    if raw.is_empty() || named {
        raw.to_string()
    } else {
        format!("Pl. {raw}")
    }
}
