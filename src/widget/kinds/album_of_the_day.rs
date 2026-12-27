//! `album_of_the_day`: one album, where to read about it and how to play it.

use super::super::data::{Obj, https, join, line, para, some};
use super::super::host::HostAction;
use super::super::limits::{LABEL_CHARS, TEXT_CHARS, TITLE_CHARS};
use super::super::tree::{Aspect, Icon, Node};
use super::{Build, link, main_button, note, section, text};

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    let artist =
        some(line(&data.text("artist"), TITLE_CHARS)).unwrap_or("Unknown Artist".to_string());
    let album = some(line(&data.text("album"), TITLE_CHARS))
        .or_else(|| some(line(&data.text("title"), TITLE_CHARS)))
        .unwrap_or("Album of the Day".to_string());
    let location = line(&data.text("location"), LABEL_CHARS);
    let pitch = para(&data.text("pitch"), TEXT_CHARS);
    let bandcamp = https(&data.text("bandcampUrl"));
    let review = https(&data.text("reviewUrl"));
    let spotify = https(&data.text("spotifyUrl"));
    let spotify_id = data.text("spotifyId");
    // What Spotify's ids look like. Anything else would not play.
    let playable = (15..=32).contains(&spotify_id.len())
        && spotify_id.bytes().all(|b| b.is_ascii_alphanumeric())
        && data.text("spotifyStatus") != "unavailable";

    if let Some(url) = https(&data.text("artUrl")) {
        build.push(Node::Image {
            url,
            alt: format!("{artist} — {album}"),
            aspect: Aspect::Square,
        });
    }
    // The album is what the card is about, so its name is a heading.
    let genre = line(&data.text("genre"), LABEL_CHARS);
    let mut about: Vec<Node> = join(&[&artist, &location, &genre], " · ")
        .map(note)
        .into_iter()
        .collect();
    if !pitch.is_empty() {
        about.push(text(pitch));
    }

    let mut buttons = Vec::new();
    if playable {
        let action = build.host(
            "play",
            HostAction::SpotifyPlay {
                album_id: spotify_id,
            },
        );
        buttons.push(main_button(
            "play",
            "Play on Spotify",
            Some(Icon::Play),
            action,
        ));
        about.push(Node::Row { children: buttons });
        buttons = Vec::new();
    }
    // Without Spotify the way to the album is the page about it.
    let page = |name: &str, label: &str, url: String, first: bool| {
        if first {
            main_button(name, label, Some(Icon::Link), link(url))
        } else {
            Node::Button {
                name: name.to_string(),
                label: label.to_string(),
                tone: Default::default(),
                icon: None,
                action: link(url),
            }
        }
    };
    if let Some(url) = bandcamp {
        buttons.push(page("bandcamp", "Bandcamp", url, !playable));
    }
    if let Some(url) = review {
        buttons.push(page(
            "review",
            "Review",
            url,
            !playable && buttons.is_empty(),
        ));
    }
    if let (Some(url), true) = (spotify, playable) {
        buttons.push(page("spotify", "Spotify", url, false));
    }
    if !buttons.is_empty() {
        about.push(Node::Row { children: buttons });
    }
    build.push(section(&album, about));
}
