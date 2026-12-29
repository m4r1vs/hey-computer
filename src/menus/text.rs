//! How the menus write texts, times and names.

use crate::store;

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
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if at_ms <= 0 {
        return String::new();
    }
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    match minutes {
        0 => "just now".to_string(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        1440..2880 => "yesterday".to_string(),
        2880..10_080 => format!("{}d ago", minutes / 1440),
        _ => {
            // `2026-12-03 14:00`, in local time.
            let date = store::format_local_timestamp(at_ms);
            let month = date.get(5..7).and_then(|m| m.parse::<usize>().ok());
            match (
                month.and_then(|m| MONTHS.get(m.wrapping_sub(1))),
                date.get(8..10),
            ) {
                (Some(month), Some(day)) => format!("{month} {day}"),
                _ => date,
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_one_line() {
        assert_eq!(clean("  a\n\tb \u{1f} c "), "a b c");
        assert_eq!(trunc("abcdef", 3), "abc…");
        assert_eq!(trunc("abc", 3), "abc");
        assert_eq!(trunc("ä€😀x", 3), "ä€😀…");
    }

    #[test]
    fn times_are_as_people_say_them() {
        const MINUTE: i64 = 60_000;
        const DAY: i64 = 1440 * MINUTE;
        let now = 1_798_560_000_000;
        for (before, said) in [
            (-MINUTE, "just now"),
            (MINUTE - 1, "just now"),
            (5 * MINUTE, "5m ago"),
            (60 * MINUTE, "1h ago"),
            (DAY - 1, "23h ago"),
            (DAY, "yesterday"),
            (2 * DAY, "2d ago"),
            (7 * DAY - 1, "6d ago"),
        ] {
            assert_eq!(ago(now - before, now), said);
        }
        // The day depends on the time zone.
        let date = ago(now - 20 * DAY, now);
        assert!(
            ["Dec 08", "Dec 09", "Dec 10"].contains(&date.as_str()),
            "{date}"
        );
        assert_eq!(ago(0, now), "");
    }

    #[test]
    fn templates_and_lists() {
        assert_eq!(fill("{n} turns", "n", 3), "3 turns");
        assert_eq!(join(["a", "", "b"]), "a · b");
        assert_eq!(join::<&str>([]), "");
    }
}
