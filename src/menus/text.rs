//! How the menus write texts, times and names.

use crate::{copy, store};

/// One line of at most `max` characters, without control characters. An ellipsis comes on top.
pub fn trunc(text: &str, max: usize) -> String {
    store::compact_single_line(text, max)
}

/// One line, whole.
pub fn clean(text: &str) -> String {
    store::compact_single_line(text, usize::MAX / 4)
}

/// When something was. Nothing for a missing time.
pub fn ago(at_ms: i64, now_ms: i64) -> String {
    if at_ms <= 0 {
        return String::new();
    }
    // `2026-12-03 14:00`, in local time.
    let (at, now) = (
        store::format_local_timestamp(at_ms),
        store::format_local_timestamp(now_ms),
    );
    let date = |time: &str| time.get(..10).unwrap_or_default().to_string();
    (copy::shared().time).ago(at_ms, now_ms, &date(&at), &date(&now))
}

/// Fills `{key}` into a text of `assets/copy.json`.
pub fn fill(template: &str, key: &str, value: impl std::fmt::Display) -> String {
    template.replace(&format!("{{{key}}}"), &value.to_string())
}

/// The parts that are not empty, as one line.
pub fn join<S: AsRef<str>>(parts: impl IntoIterator<Item = S>) -> String {
    let mut line = String::new();
    for part in parts {
        let part = part.as_ref();
        if !part.is_empty() {
            if !line.is_empty() {
                line.push_str(" · ");
            }
            line.push_str(part);
        }
    }
    line
}
