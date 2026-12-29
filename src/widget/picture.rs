//! The picture that a card's data names.
//!
//! It is a web address, which a host loads itself, or a file of the owner's
//! vault as a note embeds it. The tree only says of a file that there is one
//! (`Cover::stored`): a host asks for the picture of the card, and the daemon
//! takes the name from the data again ([`stored_picture`]) and looks for the
//! file (`crate::card_pictures`). Nothing here touches the disk.

use serde_json::Value;

use super::data::{Obj, link, seen};
use super::limits::URL_CHARS;
use super::reading::{Notes, Row};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Picture {
    /// An https address.
    Web(String),
    /// A file, by its name or its path in the vault.
    Stored(String),
}

/// What every host can draw. HEIC is not: the Linux app has no decoder for it.
/// Nor is anything that is a document and no picture, like SVG.
const ENDINGS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "gif"];

const NO_PICTURE: &str = "must be the https:// address of the photo on the page of the recipe, or the file that its own note embeds, as it stands there: \"![[Dish.jpg]]\" (jpg, png, webp or gif)";
const NOT_IN_VAULT: &str = "must name a file of the vault as the note does, \"![[Dish.jpg]]\" or \"Attachments/Dish.jpg\", and not by a path or address of the machine";

impl Picture {
    pub fn read(text: &str) -> Result<Self, &'static str> {
        let text = text.trim();
        let is_web = |scheme: &str| {
            text.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        };
        if is_web("https:") || is_web("http:") {
            return link(text).map(Self::Web);
        }
        let name = match text.strip_suffix("]]") {
            Some(embed) => {
                let name = embed
                    .strip_prefix("![[")
                    .or_else(|| embed.strip_prefix("[["))
                    .ok_or(NO_PICTURE)?;
                // Behind it stands how the note shows it: `![[Dish.jpg|300]]`.
                name.split(['|', '#']).next().unwrap_or(name).trim()
            }
            None => text,
        };
        if name.starts_with('~') || name.contains([':', '\\']) {
            return Err(NOT_IN_VAULT);
        }
        // Also a path from the root, `..` and `//`. What is hidden in a vault
        // is not part of it: settings, the trash.
        if name
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.'))
        {
            return Err(if name.is_empty() {
                NO_PICTURE
            } else {
                NOT_IN_VAULT
            });
        }
        let whole = name.chars().count() <= URL_CHARS && seen(name) == name;
        if !whole || name.contains('\n') || !is_picture_name(name) {
            return Err(NO_PICTURE);
        }
        Ok(Self::Stored(name.to_string()))
    }
}

/// Whether a file of this name is one that a card can show.
pub(crate) fn is_picture_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ending)| {
        !stem.is_empty() && !stem.ends_with('/') && {
            let ending = ending.to_ascii_lowercase();
            ENDINGS.contains(&ending.as_str())
        }
    })
}

impl Row<'_> {
    pub fn picture(&self, name: &'static str) -> Option<Picture> {
        let value = self.obj.get(name)?;
        value
            .as_str()
            .ok_or(NO_PICTURE)
            .and_then(Picture::read)
            .map_err(|reason| self.problem(name, format!("{reason}; without one leave it out")))
            .ok()
    }
}

/// The file of the vault that a card of `kind` shows, if its tree says that
/// there is one.
pub fn stored_picture(kind: &str, data: &Value) -> Option<String> {
    if kind != "recipe" {
        return None;
    }
    let notes = Notes::default();
    match Row::top(Obj::of(data), &notes).picture("image")? {
        Picture::Stored(name) => Some(name),
        Picture::Web(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_a_web_address_or_a_file_of_the_vault() {
        for (text, name) in [
            ("![[Negroni-Cocktail 1.jpg]]", "Negroni-Cocktail 1.jpg"),
            ("[[Bun.JPEG]]", "Bun.JPEG"),
            ("![[Bun.png|300]]", "Bun.png"),
            (
                " ![[Attachments/Käse Brötchen.webp]] ",
                "Attachments/Käse Brötchen.webp",
            ),
            ("Bun.gif", "Bun.gif"),
            ("Attachments/Bun.v2.jpg", "Attachments/Bun.v2.jpg"),
        ] {
            assert_eq!(
                Picture::read(text),
                Ok(Picture::Stored(name.to_string())),
                "{text}"
            );
        }
        let web = "https://example.org/a%20b";
        assert_eq!(Picture::read(web), Ok(Picture::Web(web.to_string())));
        for text in [
            "/etc/shadow.jpg",
            "//example.org/a.jpg",
            "~/a.jpg",
            "../a.jpg",
            "![[Attachments/../../a.jpg]]",
            "./a.jpg",
            ".obsidian/a.jpg",
            "Attachments//a.jpg",
            "file:///home/user/a.jpg",
            "hc://local/a.jpg",
            "C:\\a.jpg",
            "data:image/png;base64,AAAA.png",
            "![[https://example.org/a.jpg]]",
        ] {
            assert_eq!(Picture::read(text), Err(NOT_IN_VAULT), "{text}");
        }
        for text in [
            "",
            "![[]]",
            "a negroni",
            "Negroni.md",
            "a.svg",
            "a.html",
            "a.heic",
            "Attachments/jpg",
            "Dish]].jpg]]",
            "a\u{200B}.jpg",
            "a\nb.jpg",
            "![Dish](Dish.jpg)",
        ] {
            assert_eq!(Picture::read(text), Err(NO_PICTURE), "{text}");
        }
        assert_eq!(
            Picture::read("http://example.org/a.jpg"),
            Err("must be an https:// link")
        );
    }
}
