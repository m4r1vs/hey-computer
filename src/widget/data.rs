//! Reading the data of a built-in card, which Computer wrote without a schema
//! to hold it to: stored cards spell a key `meetUrl` or `meet_url`, give a
//! number as text, or leave anything out. Nothing here fails. What is missing
//! or of the wrong type reads as empty.
//!
//! Text from the data is made into what a card shows here, and three things
//! can happen to it on the way: it is cut to a limit, its white space is made
//! one space, and characters that nobody would see are taken out
//! ([`unseen`]). A kind acts on the text that it shows. Where the text names
//! something that exists (a file, a room, a task to find), the name that
//! would be acted on after any of the three is not the one that exists, so
//! such a row gets no action: that is what [`named`] is for.

use std::borrow::Cow;

use serde_json::{Map, Value};
use url::Url;

use super::limits::URL_CHARS;
use crate::store::{is_bidi_or_bad_control, is_zero_width};

/// An object of the data, or nothing where one was expected.
#[derive(Clone, Copy)]
pub(super) struct Obj<'a>(Option<&'a Map<String, Value>>);

impl<'a> Obj<'a> {
    pub fn of(value: &'a Value) -> Self {
        Obj(value.as_object())
    }

    pub fn is_some(self) -> bool {
        self.0.is_some()
    }

    /// Under the camelCase `key`, or under its snake_case spelling. `null`
    /// and an empty string count as missing, as they did in the JavaScript
    /// that drew these cards before.
    pub fn get(self, key: &str) -> Option<&'a Value> {
        let map = self.0?;
        #[cfg(test)]
        ASKED.with_borrow_mut(|asked| {
            if let Some(asked) = asked {
                asked.push((map as *const _, key.to_string()));
            }
        });
        let present = |value: &&Value| match value {
            Value::Null => false,
            Value::String(text) => !text.trim().is_empty(),
            _ => true,
        };
        map.get(key)
            .filter(present)
            .or_else(|| map.get(&snake(key)).filter(present))
    }

    /// Trimmed. A number reads as its digits.
    pub fn text(self, key: &str) -> String {
        match self.get(key) {
            Some(Value::String(text)) => text.trim().to_string(),
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        }
    }

    pub fn flag(self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(flag) => Some(*flag),
            Value::Number(number) => Some(number.as_f64() != Some(0.0)),
            Value::String(text) => match text.trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    /// A number, rounded, also when it is written as text.
    pub fn int(self, key: &str) -> Option<i64> {
        let float = match self.get(key)? {
            Value::Number(number) => match number.as_i64() {
                Some(int) => return Some(int),
                None => number.as_f64()?,
            },
            Value::String(text) => text.trim().parse::<f64>().ok()?,
            _ => return None,
        };
        // `as` saturates, and NaN becomes 0.
        float.is_finite().then(|| float.round() as i64)
    }

    /// A number with its decimals, also when it is written as text, with a
    /// comma or with its unit behind it: `"10,3 mm"`.
    pub fn num(self, key: &str) -> Option<f64> {
        let number = match self.get(key)? {
            Value::Number(number) => number.as_f64()?,
            Value::String(text) => number(text.trim())?.0,
            _ => return None,
        };
        (number.abs() < MOST).then_some(number)
    }

    pub fn list(self, key: &str) -> &'a [Value] {
        match self.get(key) {
            Some(Value::Array(list)) => list,
            _ => &[],
        }
    }

    pub fn obj(self, key: &str) -> Obj<'a> {
        Obj(self.get(key).and_then(Value::as_object))
    }
}

/// The number that `text` starts with, and what follows it. A comma is read as
/// the decimal sign.
pub(super) fn number(text: &str) -> Option<(f64, &str)> {
    let (sign, rest) = match text.strip_prefix(['-', '−']) {
        Some(rest) => (-1.0, rest),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    let whole = |text: &str| {
        text.find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(text.len())
    };
    let mut end = whole(rest);
    if end == 0 {
        return None;
    }
    if let Some(decimals) = rest[end..].strip_prefix(['.', ',']) {
        let more = whole(decimals);
        if more > 0 {
            end += 1 + more;
        }
    }
    let number: f64 = rest[..end].replace(',', ".").parse().ok()?;
    Some((sign * number, &rest[end..]))
}

/// No number of a card is as large, and written out it would fill one.
const MOST: f64 = 1e9;

#[cfg(test)]
type Asked = Vec<(*const Map<String, Value>, String)>;

#[cfg(test)]
thread_local! {
    static ASKED: std::cell::RefCell<Option<Asked>> = const { std::cell::RefCell::new(None) };
}

/// What `work` gives, and each object that it asked for a key, with the key.
#[cfg(test)]
pub(super) fn asked<T>(work: impl FnOnce() -> T) -> (T, Asked) {
    ASKED.set(Some(Vec::new()));
    let made = work();
    (made, ASKED.take().unwrap_or_default())
}

pub(super) fn snake(camel: &str) -> String {
    let mut out = String::with_capacity(camel.len() + 4);
    for ch in camel.chars() {
        if ch.is_ascii_uppercase() {
            out.push('_');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// One line of at most `max` characters: runs of white space (line breaks
/// too) become one space, what nobody would see is taken out, and what is
/// over ends in `…`.
pub(super) fn line(text: &str, max: usize) -> String {
    cut_line(text, max).0
}

/// [`line`], and whether something was cut.
pub(super) fn cut_line(text: &str, max: usize) -> (String, bool) {
    let mut out = String::with_capacity(text.len().min(max.saturating_mul(4)));
    for word in text.split_whitespace() {
        let word = seen(word);
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
    }
    cut(out, max)
}

/// [`line`], and whether that is `text` itself but for the white space
/// around it: nothing cut, nothing taken out, no white space made less. What
/// a card acts on by name has to be that.
pub(super) fn named(text: &str, max: usize) -> (String, bool) {
    let shown = line(text, max);
    let same = shown == text.trim();
    (shown, same)
}

/// Whether `path` is that of a note in the vault, seen from there: it leads
/// nowhere else, and nothing in it is hidden.
pub(crate) fn is_note(path: &str) -> bool {
    use std::path::{Component, Path};
    Path::new(path).components().all(|part| match part {
        Component::Normal(name) => name.to_str().is_some_and(|name| !name.starts_with('.')),
        _ => false,
    }) && Path::new(path).extension().is_some_and(|ext| ext == "md")
}

/// [`line`], and whether it says all that `text` says: nothing cut, and
/// nothing taken out but marks of writing direction. This is for what tells a
/// reader which thing is meant (a sender, a time, a place), and is handed on
/// as it is shown. White space may differ: clocks write `9:15 AM` with a
/// narrow space, and people type two.
pub(super) fn told(text: &str, max: usize) -> (String, bool) {
    let (shown, cut) = cut_line(text, max);
    let mut whole = !cut;
    if !plain(text) {
        scan(text, |ch, seen| {
            whole &= seen || ch.is_whitespace() || directs(ch);
        });
    }
    (shown, whole)
}

/// Several lines of at most `max` characters together, without what nobody
/// would see. Every kind of line break becomes `\n`.
pub(super) fn para(text: &str, max: usize) -> String {
    cut(seen(&breaks(text.trim())).into_owned(), max).0
}

/// Several lines without room to hide something behind: one space at most in
/// a row, none at the ends of a line, and one empty line at most.
pub(super) fn dense(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for row in text.split('\n') {
        let row = line(row, usize::MAX);
        if row.is_empty() {
            gap = true;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if gap { "\n\n" } else { "\n" });
        }
        gap = false;
        out.push_str(&row);
    }
    out
}

/// `text` with every line break written as `\n`.
fn breaks(text: &str) -> Cow<'_, str> {
    if !text.contains(['\r', '\u{85}', '\u{2028}', '\u{2029}']) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.replace("\r\n", "\n")
            .replace(['\r', '\u{85}', '\u{2028}', '\u{2029}'], "\n"),
    )
}

pub(super) fn cut(text: String, max: usize) -> (String, bool) {
    match text.char_indices().nth(max.saturating_sub(1)) {
        // The character at `max - 1` is the last that fits, unless more follow.
        Some((at, ch)) if text.len() > at + ch.len_utf8() => {
            let mut out = text[..at].trim_end().to_string();
            out.push('…');
            (out, true)
        }
        _ => (text, false),
    }
}

/// Goes through `text` and says of each character whether a reader sees it.
///
/// Not seen is what [`hidden`] says, and most of the time the two kinds of
/// character below. A model reads them all the same, and tag characters or a
/// row of variation selectors can carry a whole text.
///
/// Two of them are part of writing, and are seen where they are that:
/// - the selector of text or emoji (U+FE0E, U+FE0F) right after a character
///   that is not ASCII, which makes a check mark or a heart an emoji, or in a
///   keycap (a digit, the selector, U+20E3),
/// - a joiner (U+200C, U+200D) after a character that is not ASCII or after
///   such a selector: the emoji that are made of several (a person at a
///   computer, the rainbow flag), and the scripts that join letters or keep
///   them apart, like Persian and Sinhala.
///
/// So text in ASCII holds none, and other text one for each of its
/// characters at most. The flags of England, Scotland and Wales are written
/// with tag characters and lose them here.
fn scan(text: &str, mut each: impl FnMut(char, bool)) {
    // Whether a selector, and whether a joiner, may follow here.
    let (mut selects, mut joins) = (false, false);
    let mut before = None;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let seen = match ch {
            '\u{FE0E}' | '\u{FE0F}' => {
                let keycap = ch == '\u{FE0F}'
                    && matches!(before, Some('0'..='9' | '#' | '*'))
                    && chars.peek() == Some(&'\u{20E3}');
                let seen = selects || keycap;
                (selects, joins) = (false, seen && !keycap);
                seen
            }
            '\u{200C}' | '\u{200D}' => {
                let seen = joins;
                (selects, joins) = (false, false);
                seen
            }
            _ if hidden(ch) => {
                (selects, joins) = (false, false);
                false
            }
            _ => {
                let base = !ch.is_ascii() && !ch.is_whitespace();
                (selects, joins) = (base, base);
                true
            }
        };
        each(ch, seen);
        before = Some(ch);
    }
}

/// Whether `ch` leaves no mark where it stands: control characters but `\n`
/// and `\t`, what Unicode calls `Default_Ignorable_Code_Point` (whole blocks
/// of it, so also what a later version may put there), line breaks that are
/// not written as `\n`, and characters that are drawn as nothing or as an
/// empty space without being white space. The store has a list of its own for
/// prompts, which is shorter; whatever is on it is here too.
///
/// White space is seen, of any kind and at the end of a line too. Which kind
/// of space stands between two words can be a code, and no list prevents that:
/// two spaces or one are enough. But a model does not read such a code as
/// text, as it does with tag characters, unless text that shows tells it to.
///
/// Scripts lose something by this: Mongolian its variants of letters, old
/// Korean its fillers, Khmer two vowels that Unicode advises against.
fn hidden(ch: char) -> bool {
    is_bidi_or_bad_control(ch)
        || is_zero_width(ch)
        || matches!(
            ch,
            // Default_Ignorable_Code_Point.
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'..='\u{1160}'
                | '\u{17B4}'..='\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF0}'..='\u{FFF8}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E0FFF}'
                // Line breaks, notes between the lines, a stand-in for an object.
                | '\u{2028}'..='\u{2029}'
                | '\u{FFF9}'..='\u{FFFC}'
                // Drawn empty: a Braille cell without dots, a note without a
                // head, fillers and controls of two old scripts.
                | '\u{2800}'
                | '\u{1D159}'
                | '\u{13430}'..='\u{1345F}'
                | '\u{16FE4}'
                // Not in use, and drawn as nothing by the fonts of macOS.
                | '\u{0E00}'
                | '\u{181A}'..='\u{181F}'
                | '\u{1879}'..='\u{187F}'
                | '\u{18AB}'..='\u{18AF}'
                | '\u{208F}'
                | '\u{A48D}'..='\u{A48F}'
                | '\u{FB0F}'
        )
}

/// The marks of writing direction. Other programs put them around names and
/// times, and without them a line reads the same.
fn directs(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}' | '\u{200E}' | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Whether [`scan`] can find nothing in `text`: printable ASCII with `\n`
/// and `\t`, which is most of what a card holds.
fn plain(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b' '..=b'~' | b'\n' | b'\t'))
}

/// The first character of `text` that a reader does not see.
pub(super) fn unseen(text: &str) -> Option<char> {
    if plain(text) {
        return None;
    }
    let mut first = None;
    scan(text, |ch, seen| {
        if !seen && first.is_none() {
            first = Some(ch);
        }
    });
    first
}

/// `text` without the characters that a reader does not see.
pub(super) fn seen(text: &str) -> Cow<'_, str> {
    if unseen(text).is_none() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    scan(text, |ch, seen| {
        if seen {
            out.push(ch);
        }
    });
    Cow::Owned(out)
}

/// `text` with each character that a reader does not see written out, as in
/// `⟨U+200B⟩`.
pub(super) fn spelled(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    scan(text, |ch, seen| {
        if seen {
            out.push(ch);
        } else {
            out.push_str(&format!("⟨U+{:04X}⟩", u32::from(ch)));
        }
    });
    out
}

/// Why text with `ch` in it is refused.
pub(super) fn unseen_reason(ch: char) -> String {
    let what = if ch.is_control() {
        "a control character"
    } else {
        "a character that cannot be seen"
    };
    format!("holds {what} (U+{:04X}); write it without", u32::from(ch))
}

/// The non-empty parts, joined.
pub(super) fn join(parts: &[&str], separator: &str) -> Option<String> {
    let parts: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(separator))
}

pub(super) fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// A link a card may carry, as it is sent and opened: https, with a host and
/// without a user name in front of it, in the spelling that the parser gives
/// it. Or why it is none.
///
/// `https://bank.example@evil.example/` goes to `evil.example`, which is why
/// a user name is refused. The parser takes white space out of a link and
/// reads `\` as `/`, so what it would change that way is refused before it
/// gets there, with the characters that could end an attribute or a tag. An
/// apostrophe is one of those too, and stands in the names of real pages, so
/// it is sent as `%27`. Joiners and selectors belong to emoji and to scripts
/// like Persian, and the parser writes them out as `%E2%80%8D`. It does that
/// only after the host, so only there they may stand.
pub(super) fn link(raw: &str) -> Result<String, &'static str> {
    let raw = raw.trim();
    let odd =
        |ch: char| ch.is_whitespace() || hidden(ch) || matches!(ch, '"' | '<' | '>' | '\\' | '`');
    let joins = |ch: char| matches!(ch, '\u{200C}' | '\u{200D}' | '\u{FE0E}' | '\u{FE0F}');
    let Some(rest) = raw.strip_prefix("https://") else {
        return Err("must be an https:// link");
    };
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if host.chars().any(odd) || path.chars().any(|ch| odd(ch) && !joins(ch)) {
        return Err(
            "must be a link without spaces, double quotes, angle brackets, backslashes, backticks or characters that cannot be seen",
        );
    }
    let Ok(url) = Url::parse(raw) else {
        return Err("is not a link that can be read");
    };
    if url.scheme() != "https" || url.host_str().is_none_or(str::is_empty) {
        return Err("must be an https:// link with a host");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("must be a link without a user name before the host");
    }
    let url = String::from(url).replace('\'', "%27");
    if url.chars().count() > URL_CHARS {
        return Err("is too long for a link");
    }
    Ok(url)
}

/// [`link`], or nothing: a kind drops a link that is none, and the row it
/// stood in stays.
pub(super) fn https(raw: &str) -> Option<String> {
    link(raw).ok()
}

/// An id that the data gave to one of its rows, if it looks like one. It goes
/// into what Computer is asked to do, so it must not be a sentence.
pub(super) fn id(raw: &str) -> Option<String> {
    let fine = !raw.is_empty()
        && raw.len() <= 64
        && raw.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':' | '!' | '#')
        });
    fine.then(|| raw.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_either_spelling_and_treats_empty_as_missing() {
        let data = json!({"meetUrl": "", "meet_url": "https://meet.example/abc", "count": "12.6",
            "done": 1, "none": null});
        let obj = Obj::of(&data);
        assert_eq!(obj.text("meetUrl"), "https://meet.example/abc");
        assert_eq!(obj.int("count"), Some(13));
        assert_eq!(obj.flag("done"), Some(true));
        assert_eq!(obj.text("none"), "");
        assert!(obj.list("missing").is_empty());
        assert!(!Obj::of(&json!("text")).obj("x").is_some());
    }

    #[test]
    fn cuts_on_characters_and_says_so() {
        assert_eq!(cut_line("  a \n b  ", 10), ("a b".to_string(), false));
        assert_eq!(cut_line("äöüäöü", 6), ("äöüäöü".to_string(), false));
        assert_eq!(cut_line("äöüäöüx", 6), ("äöüäö…".to_string(), true));
        assert_eq!(para(" a\r\nb\rc\u{2028}d ", 10), "a\nb\nc\nd");
    }

    #[test]
    fn dense_text_has_no_hidden_middle() {
        let far = format!("Book it.{}Pay for it.", "\n \t\n\u{3000}".repeat(50));
        assert_eq!(dense(&far), "Book it.\n\nPay for it.");
        assert_eq!(dense("a\u{A0}\u{2003}  b \n  c\n\n"), "a b\nc");
        assert_eq!(dense("\n\n"), "");
    }

    #[test]
    fn a_name_is_the_text_itself_or_it_is_not_one() {
        assert_eq!(named(" Pay rent ", 20), ("Pay rent".to_string(), true));
        assert_eq!(named("Pay  rent", 20), ("Pay rent".to_string(), false));
        assert_eq!(named("Pay\trent", 20), ("Pay rent".to_string(), false));
        assert_eq!(named("Pay\u{200B}rent", 20), ("Payrent".to_string(), false));
        assert_eq!(
            named("Pay rent and more", 8),
            ("Pay ren…".to_string(), false)
        );
        let persian = "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}";
        assert_eq!(named(persian, 20), (persian.to_string(), true));
        assert_eq!(named("", 20), (String::new(), true));
    }

    #[test]
    fn what_is_told_may_differ_in_its_white_space() {
        for (text, shown) in [
            ("9:15\u{202F}AM", "9:15 AM"),
            ("~\u{202F}Maria", "~ Maria"),
            ("\u{2068}Maria\u{2069}", "Maria"),
            ("Ada  L.\n", "Ada L."),
        ] {
            assert_eq!(told(text, 20), (shown.to_string(), true), "{text:?}");
        }
        for text in [
            "to\u{200B}day",
            "to\u{3164}day",
            "to\u{E0041}day",
            "today\0",
        ] {
            assert_eq!(told(text, 20), ("today".to_string(), false), "{text:?}");
        }
        assert_eq!(told("tomorrow", 5), ("tomo…".to_string(), false));
    }

    #[test]
    fn what_nobody_sees_is_found_and_writing_is_left_alone() {
        // Part of writing: emoji with a selector, with joiners, with both,
        // a keycap, and scripts that join or keep apart.
        for fine in [
            "plain text\twith a tab\nand a line",
            "done \u{2714}\u{FE0F}",
            "\u{1F469}\u{200D}\u{1F4BB} at work",
            "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{1F44D}\u{1F3FD} \u{2764}\u{FE0F}",
            "1\u{FE0F}\u{20E3} first",
            "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}",
            "\u{0DC1}\u{0DCA}\u{200D}\u{0DBB}\u{0DD3}",
            "Zoë — naïve café",
        ] {
            assert_eq!(unseen(fine), None, "{fine:?}");
            assert_eq!(seen(fine), fine);
            assert_eq!(spelled(fine), fine);
            assert_eq!(para(fine, 200), fine);
        }
        // Not part of it.
        for (bad, ch) in [
            ("a\u{200B}b", '\u{200B}'),
            ("a\u{200D}b", '\u{200D}'),
            ("a\u{200C}b", '\u{200C}'),
            ("a\u{FE0F}", '\u{FE0F}'),
            ("1\u{FE0F}", '\u{FE0F}'),
            ("\u{200D}x", '\u{200D}'),
            ("\u{2714}\u{FE0F}\u{FE0F}", '\u{FE0F}'),
            ("\u{2714}\u{200D}\u{200D}", '\u{200D}'),
            ("\u{2714} \u{200D}", '\u{200D}'),
            ("a\u{202E}b", '\u{202E}'),
            ("a\u{2066}b", '\u{2066}'),
            ("a\0b", '\0'),
            ("a\u{1B}[31mb", '\u{1B}'),
            ("a\rb", '\r'),
            ("a\u{E0041}b", '\u{E0041}'),
            ("\u{1F3F4}\u{E0067}\u{E0062}\u{E007F}", '\u{E0067}'),
            ("a\u{FEFF}b", '\u{FEFF}'),
            ("a\u{AD}b", '\u{AD}'),
            ("a\u{2028}b", '\u{2028}'),
            ("\u{845B}\u{E0100}", '\u{E0100}'),
            // Characters that look like nothing, also with a selector.
            ("a\u{3164}b", '\u{3164}'),
            ("a\u{3164}\u{FE0F}b", '\u{3164}'),
            ("a\u{115F}b", '\u{115F}'),
            ("a\u{1160}b", '\u{1160}'),
            ("a\u{FFA0}b", '\u{FFA0}'),
            ("a\u{2800}b", '\u{2800}'),
            ("a\u{17B4}b", '\u{17B4}'),
            ("a\u{180B}b", '\u{180B}'),
            ("a\u{2065}b", '\u{2065}'),
            ("a\u{FFF0}b", '\u{FFF0}'),
            ("a\u{FFFC}b", '\u{FFFC}'),
            ("a\u{1D159}b", '\u{1D159}'),
            ("a\u{E0080}b", '\u{E0080}'),
            ("a\u{0E00}b", '\u{0E00}'),
            ("a\u{208F}b", '\u{208F}'),
            ("a\u{E0FFF}b", '\u{E0FFF}'),
            // The selectors that are not of text or emoji.
            ("\u{845B}\u{FE00}", '\u{FE00}'),
            ("\u{2714}\u{FE0D}", '\u{FE0D}'),
        ] {
            assert_eq!(unseen(bad), Some(ch), "{bad:?}");
            assert_eq!(unseen(&seen(bad)), None, "{bad:?}");
        }
        assert_eq!(seen("a\u{200B}b\0c"), "abc");
        assert_eq!(spelled("a\u{200B}b\u{E0041}"), "a⟨U+200B⟩b⟨U+E0041⟩");
        assert_eq!(line("a\u{200B}b \u{200B} c\rd\0", 20), "ab c d");
        assert_eq!(
            unseen_reason('\u{1B}'),
            "holds a control character (U+001B); write it without"
        );
        assert_eq!(
            unseen_reason('\u{200B}'),
            "holds a character that cannot be seen (U+200B); write it without"
        );
    }

    #[test]
    fn only_https_links_pass_and_as_the_parser_spells_them() {
        assert_eq!(
            https(" https://example.org/a "),
            Some("https://example.org/a".into())
        );
        assert_eq!(
            https("https://example.org"),
            Some("https://example.org/".into())
        );
        assert_eq!(
            https("https://EXAMPLE.org:443/a/../b?q=1#f"),
            Some("https://example.org/b?q=1#f".into())
        );
        assert_eq!(
            https("https://m\u{FC}ller.example/stra\u{DF}e"),
            Some("https://xn--mller-kva.example/stra%C3%9Fe".into())
        );
        for (bad, why) in [
            ("http://example.org", "must be an https:// link"),
            ("javascript:alert(1)", "must be an https:// link"),
            ("HTTPS://example.org", "must be an https:// link"),
            ("https://", "is not a link that can be read"),
            ("https:///", "is not a link that can be read"),
            (
                "https://good.example@evil.example/",
                "must be a link without a user name before the host",
            ),
            (
                "https://good.example:pw@evil.example/",
                "must be a link without a user name before the host",
            ),
        ] {
            assert_eq!(link(bad), Err(why), "{bad:?}");
        }
        for bad in [
            "https://example.org/a b",
            "https://example.org/a\tb",
            "https://exa\nmple.org/",
            "https://example.org/\"onload=\"x",
            "https://example.org/a`b",
            "https://example.org/<script>",
            "https://example.org\\@evil.example/",
            "https://exa\u{200B}mple.org/",
            "https://example.org/\u{202E}gpj.exe",
            "https://exa\u{200D}mple.org/",
            "https://example.org/\u{3164}",
            "https://example.org/a\0",
        ] {
            assert_eq!(
                link(bad),
                Err(
                    "must be a link without spaces, double quotes, angle brackets, backslashes, backticks or characters that cannot be seen"
                ),
                "{bad:?}"
            );
        }
        let long = format!("https://example.org/{}", "a".repeat(URL_CHARS));
        assert_eq!(link(&long), Err("is too long for a link"));
        // An apostrophe is in the names of real pages.
        assert_eq!(
            https("https://wiki.example/It's_a_Wonderful_Life?x='y'#it's"),
            Some("https://wiki.example/It%27s_a_Wonderful_Life?x=%27y%27#it%27s".into())
        );
        // Joiners and selectors are written out, after the host only.
        assert_eq!(
            https("https://example.org/\u{2764}\u{FE0F}?q=\u{06CC}\u{200C}\u{062E}"),
            Some("https://example.org/%E2%9D%A4%EF%B8%8F?q=%DB%8C%E2%80%8C%D8%AE".into())
        );
        // What comes out holds nothing that could end an attribute or a tag.
        for raw in [
            "https://example.org/a|b{c}^d",
            "https://example.org/?q=a%22b",
            "https://example.org/it's",
        ] {
            let url = https(raw).unwrap();
            assert!(
                !url.contains(['"', '\'', '<', '>', ' ', '\\', '`']),
                "{url}"
            );
        }
    }
}
