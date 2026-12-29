//! The fixed words of the kinds that speak the language of the answer
//! (`weather`, `recipe`), and how each language writes numbers, days and
//! amounts. German if the data says `de`, else English.

use time::{Date, Month, Weekday};

use super::super::data::Obj;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lang {
    De,
    En,
}

/// Every fixed word: `(English, German)`.
pub(super) type Word = (&'static str, &'static str);

pub(super) const WEATHER: Word = ("Weather", "Wetter");
pub(super) const FEELS: Word = ("Feels like", "Fühlt sich an wie");
pub(super) const FEELS_FIGURE: Word = ("Feels like", "Gefühlt");
pub(super) const RAIN: Word = ("Rain", "Regen");
pub(super) const RAIN_TODAY: Word = ("Rain left today", "Regen noch heute");
pub(super) const PRECIPITATION: Word = ("Precipitation", "Niederschlag");
pub(super) const NO_RAIN: Word = ("No rain", "Kein Regen");
pub(super) const CHANCE: Word = ("Chance of rain", "Regenrisiko");
pub(super) const IN_MM: Word = ("in mm", "in mm");
pub(super) const IN_MM_HOURLY: Word = ("in mm per hour", "in mm je Stunde");
pub(super) const WIND: Word = ("Wind", "Wind");
pub(super) const GUSTS: Word = ("Gusts", "Böen");
pub(super) const GUSTS_LABEL: Word = ("Gusts in km/h", "Böen in km/h");
pub(super) const WIND_AND_GUSTS: Word = ("Wind and gusts", "Wind und Böen");
pub(super) const HUMIDITY: Word = ("Humidity", "Luftfeuchte");
pub(super) const SUN: Word = ("Sun", "Sonne");
pub(super) const SUNRISE: Word = ("Sunrise", "Sonnenaufgang");
pub(super) const SUNSET: Word = ("Sunset", "Sonnenuntergang");
pub(super) const LOW: Word = ("Low", "Tiefstwert");
pub(super) const TODAY: Word = ("Today", "Heute");
pub(super) const NOW: Word = ("Now", "Jetzt");
pub(super) const BY_THE_HOUR: Word = ("Hour by hour", "Stunde für Stunde");
pub(super) const LEVEL: Word = ("Level", "Stufe");
pub(super) const SOURCE: Word = ("Source", "Quelle");

pub(super) const RECIPE: Word = ("Recipe", "Rezept");
pub(super) const SERVINGS: Word = ("Servings", "Portionen");
pub(super) const MAKES: Word = ("For", "Für");
pub(super) const INGREDIENTS: Word = ("Ingredients", "Zutaten");
pub(super) const METHOD: Word = ("Method", "Zubereitung");
pub(super) const STEP: Word = ("Step", "Schritt");
pub(super) const TO_THE_LIST: Word = ("Add to shopping list", "Auf die Einkaufsliste");
pub(super) const TO_THE_PAGE: Word = ("Open page", "Zur Seite");

/// Units that change with their number, in the singular and the plural. Those
/// of both languages together: no word means something else in the other.
const PLURALS: &[(&str, &str)] = &[
    ("Portion", "Portionen"),
    ("Glas", "Gläser"),
    ("Laib", "Laibe"),
    ("Person", "Personen"),
    ("Blech", "Bleche"),
    ("Zweig", "Zweige"),
    ("Zehe", "Zehen"),
    ("Scheibe", "Scheiben"),
    ("Dose", "Dosen"),
    ("Prise", "Prisen"),
    ("Blatt", "Blätter"),
    ("Stange", "Stangen"),
    ("Tasse", "Tassen"),
    ("Packung", "Packungen"),
    ("Kugel", "Kugeln"),
    ("Flasche", "Flaschen"),
    ("serving", "servings"),
    ("glass", "glasses"),
    ("drink", "drinks"),
    ("loaf", "loaves"),
    ("cup", "cups"),
    ("tablespoon", "tablespoons"),
    ("teaspoon", "teaspoons"),
    ("ounce", "ounces"),
    ("pound", "pounds"),
    ("clove", "cloves"),
    ("slice", "slices"),
    ("sprig", "sprigs"),
    ("can", "cans"),
    ("pinch", "pinches"),
    ("dash", "dashes"),
    ("handful", "handfuls"),
    ("leaf", "leaves"),
    ("stick", "sticks"),
    ("stalk", "stalks"),
    ("bunch", "bunches"),
    ("piece", "pieces"),
    ("cookie", "cookies"),
];

impl Lang {
    pub fn of(data: Obj<'_>) -> Self {
        let lang = data.text("lang").to_lowercase();
        if lang == "de"
            || lang.starts_with("de-")
            || lang.starts_with("de_")
            || lang == "deutsch"
            || lang == "german"
        {
            Lang::De
        } else {
            Lang::En
        }
    }

    pub fn say(self, word: Word) -> &'static str {
        match self {
            Lang::En => word.0,
            Lang::De => word.1,
        }
    }

    /// `value` with at most `places` decimals and without zeros at the end.
    pub fn decimal(self, value: f64, places: usize) -> String {
        // The format would make 2.5 a 2, and what is rounded elsewhere is 3.
        let value = if places == 0 { value.round() } else { value };
        let mut text = format!("{value:.places$}");
        if text.contains('.') {
            text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
        }
        if text == "-0" {
            text = "0".to_string();
        }
        if self == Lang::De {
            text = text.replace('.', ",");
        }
        text.replace('-', "−")
    }

    /// `+3 more not shown`
    pub fn more(self, hidden: usize) -> String {
        match self {
            Lang::En => format!("+{hidden} more not shown"),
            Lang::De => format!("+{hidden} weitere nicht gezeigt"),
        }
    }

    /// `28 December` of a day, with its weekday in front.
    pub fn long_day(self, date: Date) -> String {
        let (weekday, month) = (self.weekday(date), self.month(date.month()));
        match self {
            Lang::En => format!("{weekday}, {} {month}", date.day()),
            Lang::De => format!("{weekday}, {}. {month}", date.day()),
        }
    }

    /// `28 December`, `28. Dezember`
    pub fn day_and_month(self, date: Date) -> String {
        let month = self.month(date.month());
        match self {
            Lang::En => format!("{} {month}", date.day()),
            Lang::De => format!("{}. {month}", date.day()),
        }
    }

    /// The first twelve as words, as they stand in a sentence. The one in
    /// German is that of `ein Job`; who needs `eine` writes it.
    pub fn count(self, number: u64) -> String {
        const WORDS: [Word; 13] = [
            ("no", "kein"),
            ("one", "ein"),
            ("two", "zwei"),
            ("three", "drei"),
            ("four", "vier"),
            ("five", "fünf"),
            ("six", "sechs"),
            ("seven", "sieben"),
            ("eight", "acht"),
            ("nine", "neun"),
            ("ten", "zehn"),
            ("eleven", "elf"),
            ("twelve", "zwölf"),
        ];
        match usize::try_from(number).ok().and_then(|at| WORDS.get(at)) {
            Some(word) => self.say(*word).to_string(),
            None => self.grouped(number),
        }
    }

    /// `48.213`, `48,213`
    pub fn grouped(self, number: u64) -> String {
        let digits = number.to_string();
        let mut text = String::new();
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                text.push_str(self.say((",", ".")));
            }
            text.push(digit);
        }
        text
    }

    /// `A`, `A and B`, `A, B and C`
    pub fn all(self, names: &[String]) -> String {
        match names {
            [] => String::new(),
            [one] => one.clone(),
            [first @ .., last] => {
                format!("{} {} {last}", first.join(", "), self.say(("and", "und")))
            }
        }
    }

    /// `Mon`, `Mo`
    pub fn short_day(self, date: Date) -> String {
        let letters = if self == Lang::De { 2 } else { 3 };
        self.weekday(date).chars().take(letters).collect()
    }

    pub fn weekday(self, date: Date) -> &'static str {
        self.say(match date.weekday() {
            Weekday::Monday => ("Monday", "Montag"),
            Weekday::Tuesday => ("Tuesday", "Dienstag"),
            Weekday::Wednesday => ("Wednesday", "Mittwoch"),
            Weekday::Thursday => ("Thursday", "Donnerstag"),
            Weekday::Friday => ("Friday", "Freitag"),
            Weekday::Saturday => ("Saturday", "Samstag"),
            Weekday::Sunday => ("Sunday", "Sonntag"),
        })
    }

    pub fn month(self, month: Month) -> &'static str {
        self.say(match month {
            Month::January => ("January", "Januar"),
            Month::February => ("February", "Februar"),
            Month::March => ("March", "März"),
            Month::April => ("April", "April"),
            Month::May => ("May", "Mai"),
            Month::June => ("June", "Juni"),
            Month::July => ("July", "Juli"),
            Month::August => ("August", "August"),
            Month::September => ("September", "September"),
            Month::October => ("October", "Oktober"),
            Month::November => ("November", "November"),
            Month::December => ("December", "Dezember"),
        })
    }

    /// A time of day in a sentence: `14:20 Uhr`, `15 Uhr`, `14:20`.
    pub fn clock(self, clock: Clock) -> String {
        match (self, clock.minute) {
            (Lang::De, 0) => format!("{} Uhr", clock.hour),
            (Lang::De, _) => format!("{} Uhr", clock.short()),
            (Lang::En, _) => format!("{}:{:02}", clock.hour, clock.minute),
        }
    }
}

/// `unit` as it goes with `amount`. One that is not in the table stays.
pub(super) fn plural(unit: &str, amount: f64) -> String {
    let known = PLURALS
        .iter()
        .find(|(one, many)| *one == unit || *many == unit);
    match known {
        Some((one, many)) => if amount > 1.0 { many } else { one }.to_string(),
        None => unit.to_string(),
    }
}

/// The day that `text` begins with: `2026-12-28`, `28.12.2026`.
pub(super) fn date(text: &str) -> Option<Date> {
    dated(text).map(|(date, _)| date)
}

/// The day that `text` begins with, and what stands behind it.
pub(super) fn dated(text: &str) -> Option<(Date, &str)> {
    let (day, rest) = text.split_once(['T', ' ']).unwrap_or((text, ""));
    // `28.12.2026, 14:20` and `28.12.2026 um 14:20`
    let day = day.trim_end_matches(',');
    let rest = rest.trim_start();
    let rest = ["um ", "at "]
        .iter()
        .find_map(|word| rest.strip_prefix(word))
        .unwrap_or(rest);
    let (year, month, day) = match (numbers(day, '-'), numbers(day, '.')) {
        (Some([year, month, day]), _) | (_, Some([day, month, year])) => (year, month, day),
        _ => return None,
    };
    // Of two digits it is not said which hundred they are in.
    if !(1000..=9999).contains(&year) {
        return None;
    }
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    let date = Date::from_calendar_date(i32::from(year), month, u8::try_from(day).ok()?).ok()?;
    Some((date, rest))
}

/// Whether `text` is written like a day in the calendar and is none that can
/// be read: `2026-02-30`, `12/28/2026`.
pub(super) fn no_date(text: &str) -> bool {
    let day = text.split(['T', ' ']).next().unwrap_or(text);
    let day = day.trim_end_matches(',');
    date(text).is_none() && ['-', '.', '/'].iter().any(|by| numbers(day, *by).is_some())
}

fn numbers(text: &str, by: char) -> Option<[u16; 3]> {
    let mut parts = text.split(by).map(|part| part.parse().ok());
    let three = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(three)
}

/// Sorts of dishes as Computer is told of them, in English and German.
const CATEGORIES: &[Word] = &[
    ("Drink", "Drink"),
    ("Bread", "Brot"),
    ("Dessert", "Nachtisch"),
    ("Cake", "Kuchen"),
    ("Fish", "Fisch"),
    ("Soup", "Suppe"),
    ("Salad", "Salat"),
    ("Breakfast", "Frühstück"),
    ("Main", "Hauptgericht"),
    ("Main course", "Hauptgericht"),
    ("Main dish", "Hauptgericht"),
    ("Side dish", "Beilage"),
];

impl Lang {
    /// `category` as it stands on a card: `bread` is `Brot`.
    pub fn category(self, category: &str) -> String {
        match CATEGORIES
            .iter()
            .find(|(word, _)| word.eq_ignore_ascii_case(category))
        {
            Some(word) => self.say(*word).to_string(),
            None => super::capital(category),
        }
    }
}

/// Whether `word` is a unit of what is counted, for a name that begins with an
/// amount: `2 Zehen Knoblauch`.
pub(super) fn is_unit(word: &str) -> bool {
    const OTHERS: &[&str] = &[
        "cl",
        "dl",
        "oz",
        "lb",
        "lbs",
        "Stück",
        "Stk.",
        "Bund",
        "Päckchen",
        "Pck.",
        "Pkg.",
        "Würfel",
        "Becher",
        "Knolle",
        "Knollen",
        "Ds.",
    ];
    OTHERS.contains(&word)
        || PLURALS
            .iter()
            .any(|(one, many)| *one == word || *many == word)
}

/// A time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Clock {
    pub hour: u8,
    pub minute: u8,
}

impl Clock {
    /// `14:20`, `14`, `14:20 Uhr`, `2:20 pm`, or what stands behind a date.
    /// Anything else is not a time.
    pub fn of(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = match dated(text) {
            Some((_, time)) => time,
            None => text,
        }
        .trim()
        .to_lowercase();
        // `08.37 Uhr`
        let text = match text.split_once('.') {
            Some((hour, minute))
                if hour.len() <= 2
                    && minute.len() >= 2
                    && minute.bytes().take(2).all(|byte| byte.is_ascii_digit()) =>
            {
                format!("{hour}:{minute}")
            }
            _ => text,
        };
        let digits = text.find(|ch: char| !ch.is_ascii_digit() && ch != ':');
        let (time, rest) = text.split_at(digits.unwrap_or(text.len()));
        let (hour, minute) = match time.split_once(':') {
            // Seconds are of no interest.
            Some((hour, minute)) => (hour, minute.split(':').next()?),
            None => (time, "0"),
        };
        let (mut hour, minute): (u8, u8) = (hour.parse().ok()?, minute.parse().ok()?);
        match rest.trim() {
            "" | "uhr" | "h" => {}
            "am" if (1..=12).contains(&hour) => hour %= 12,
            "pm" if (1..=12).contains(&hour) => hour = hour % 12 + 12,
            // `+01:00` and `z` are the zone of the place itself.
            zone if time.contains(':') && (zone.starts_with(['+', '-']) || zone == "z") => {}
            part if time.matches(':').count() == 2 && part.starts_with('.') => {}
            _ => return None,
        }
        (hour < 24 && minute < 60).then_some(Self { hour, minute })
    }

    pub fn minutes(self) -> i32 {
        i32::from(self.hour) * 60 + i32::from(self.minute)
    }

    /// `15`, `14:20`
    pub fn short(self) -> String {
        match self.minute {
            0 => self.hour.to_string(),
            minute => format!("{}:{minute:02}", self.hour),
        }
    }

    /// `8:00`, `14:20`
    pub fn full(self) -> String {
        format!("{}:{:02}", self.hour, self.minute)
    }
}
