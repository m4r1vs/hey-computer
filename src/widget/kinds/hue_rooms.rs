//! `hue_rooms`: the lights of each room, and the scenes.
//!
//! A room and a scene are addressed by their names. One whose name the card
//! cannot show as it is has no control here.

use super::super::data::{Obj, line, named, some};
use super::super::host::{HostAction, HueWhat, WARMTH};
use super::super::limits::{LABEL_CHARS, OPTIONS};
use super::super::tree::Node;
use super::{Build, button, more, note, section, shown, text};

const ROOMS: usize = 16;

/// The scene that is none: it turns the rooms of the card off. Older data has
/// it among the scenes. Here it is a button of its own, because the scenes
/// belong to one room and this does not.
const ALL_OFF: &str = "All Off";

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    struct Room {
        index: usize,
        name: String,
        /// Whether the name is shown as the data has it.
        addressed: bool,
        on: bool,
        level: i32,
        warmth: Option<&'static str>,
    }
    let (listed, hidden) = shown(data.list("rooms"), ROOMS);
    let rooms: Vec<Room> = listed
        .filter_map(|(index, room)| {
            let room = Obj::of(room);
            let (name, addressed) = named(&room.text("name"), LABEL_CHARS);
            let name = some(name)?;
            let level = room.int("brightness").unwrap_or(0).clamp(0, 100) as i32;
            let on = room.flag("on").unwrap_or(false) && level > 0;
            let warmth = room.int("tempMirek").map(|mirek| match mirek {
                i64::MIN..=265 => WARMTH[0].0,
                266..=345 => WARMTH[1].0,
                _ => WARMTH[2].0,
            });
            Some(Room {
                index,
                addressed,
                name,
                on,
                level: if on { level } else { 0 },
                warmth,
            })
        })
        .collect();
    let every: Vec<String> = rooms
        .iter()
        .filter(|room| room.addressed)
        .map(|room| room.name.clone())
        .collect();

    if !every.is_empty() {
        build.push(Node::Count {
            of: "room".to_string(),
            label: "on".to_string(),
        });
    }

    let mut scenes: Vec<String> = Vec::new();
    for scene in data.list("scenes") {
        let (scene, addressed) = named(scene.as_str().unwrap_or(""), LABEL_CHARS);
        let room_for = scenes.len() < OPTIONS && !scenes.contains(&scene);
        if !scene.is_empty() && addressed && room_for && !scene.eq_ignore_ascii_case(ALL_OFF) {
            scenes.push(scene);
        }
    }
    // The room that the scenes belong to is part of what choosing one does,
    // so the label says it.
    let (room, addressed) = named(&data.text("room"), LABEL_CHARS - 20);
    if !addressed {
        build.push(note(
            "The room of these scenes cannot be shown as it is, so no scene can be chosen from here.",
        ));
    } else if !scenes.is_empty() {
        let active = line(&data.text("activeScene"), LABEL_CHARS);
        let room = some(room);
        let label = match &room {
            Some(room) => format!("Scene in {room}"),
            None => "Scene".to_string(),
        };
        let action = build.host("scene", HostAction::HueScene { room });
        build.push(Node::Choice {
            name: "scene".to_string(),
            label,
            value: Some(active).filter(|active| scenes.contains(active)),
            action,
            children: scenes
                .into_iter()
                .map(|scene| Node::Opt {
                    value: scene.clone(),
                    label: scene,
                })
                .collect(),
        });
    }

    if !every.is_empty() {
        let action = build.host("off", HostAction::HueAllOff { rooms: every });
        build.push(button("off", ALL_OFF, action));
    }

    let mut cells = Vec::new();
    for room in &rooms {
        if !room.addressed {
            let state = if room.on {
                format!("On · {}%", room.level)
            } else {
                "Off".to_string()
            };
            cells.push(section(
                &room.name,
                vec![
                    text(state),
                    note("The name of this room cannot be shown as it is, so it cannot be set from here."),
                ],
            ));
            continue;
        }
        let set = |build: &mut Build, part: &str, what: HueWhat| {
            let name = format!("room.{}.{part}", room.index);
            let action = build.host(
                &name,
                HostAction::HueSet {
                    room: room.name.clone(),
                    index: room.index,
                    what,
                },
            );
            (name, action)
        };
        let (on, on_action) = set(build, "on", HueWhat::Power);
        let (level, level_action) = set(build, "level", HueWhat::Level);
        let (warmth, warmth_action) = set(build, "warmth", HueWhat::Warmth);
        cells.push(section(
            &room.name,
            vec![
                Node::Toggle {
                    name: on,
                    label: "On".to_string(),
                    checked: room.on,
                    action: on_action,
                },
                Node::Slider {
                    name: level,
                    label: "Brightness".to_string(),
                    min: 0,
                    max: 100,
                    step: 1,
                    value: room.level,
                    unit: Some("%".to_string()),
                    action: level_action,
                },
                Node::Choice {
                    name: warmth,
                    label: "Warmth".to_string(),
                    value: room.warmth.map(str::to_string),
                    action: warmth_action,
                    children: WARMTH
                        .iter()
                        .map(|(value, label, _)| Node::Opt {
                            value: value.to_string(),
                            label: label.to_string(),
                        })
                        .collect(),
                },
            ],
        ));
    }
    if !cells.is_empty() {
        build.push(Node::Grid { children: cells });
    }
    if let Some(note) = more(hidden) {
        build.push(note);
    }
}
