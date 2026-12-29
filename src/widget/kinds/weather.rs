//! `weather`: what it is like now, and the days or the hours to come.
//!
//! The card's cover is about now, or about today's or the first point if the
//! data gives no temperature for now. Every other point has a cover of its
//! own. Nothing here knows what day it is: a day is called today only if the
//! data says so, by its label or by the date that `now.time` begins with.
//!
//! [`check`] and [`fill`] read the data with the same functions ([`Told`]).

use serde_json::Value;
use time::{Date, Month};

use super::super::data::{Obj, join, line, para, some};
use super::super::limits::{LABEL_CHARS, SUBTITLE_CHARS, TITLE_CHARS};
use super::super::reading::{Notes, Row, Scale, says_nothing};
use super::super::sight;
use super::super::tree::{Cover, Figure, Icon, Node, Per, Point, Scene, Sky, Tone};
use super::words::{self, Clock, Lang};
use super::{Build, Item, button, link, list, note, plain_cover};

const DAYS: usize = 14;
const HOURS: usize = 24;
const WARNINGS: usize = 3;
const FIGURES: usize = 6;

/// Rain that fills the band, if no point has more: a wet day, and a hard
/// shower. So a drizzle looks like one also in a dry week.
const FULL_DAY_MM: f64 = 10.0;
const FULL_HOUR_MM: f64 = 4.0;
/// What the least rain is drawn as, so that it can be seen.
const LEAST_BAR: f64 = 30.0;
/// A gust of Beaufort 9 breaks branches: from here on the German weather
/// service warns.
const DANGEROUS_GUST: f64 = 75.0;

const TEMPERATURE: Scale = Scale {
    unit: "°C",
    written: &["°", "°c", "c", "grad", "grad celsius", "degrees", "celsius"],
    least: -90.0,
    // So that degrees Fahrenheit are noticed, in summer at least.
    most: 60.0,
};
const RAIN: Scale = Scale {
    unit: "mm",
    written: &["mm", "mm/h", "l/m²", "l/m2"],
    least: 0.0,
    most: 2000.0,
};
const WIND: Scale = Scale {
    unit: "km/h",
    written: &["km/h", "kmh", "kph"],
    least: 0.0,
    most: 500.0,
};
const PERCENT: Scale = Scale {
    unit: "%",
    written: &["%", "percent", "prozent"],
    least: 0.0,
    most: 100.0,
};

/// The data as it was read.
struct Told<'a> {
    lang: Lang,
    now: Option<Now>,
    days: Vec<Span>,
    more_days: usize,
    hours: Vec<Span>,
    more_hours: usize,
    facts: Vec<Figure>,
    warnings: Vec<Node>,
    page: Option<String>,
    top: Row<'a>,
}

impl<'a> Told<'a> {
    fn of(top: &Row<'a>) -> Self {
        let lang = Lang::of(top.obj);
        let now = top.object("now", "{\"time\", \"temp\", \"sky\"}");
        let now = now.obj.is_some().then(|| Now::of(&now));
        let day = "{\"date\", \"sky\", \"min\", \"max\", \"rain\", \"gust\"}";
        let hour = "{\"time\", \"sky\", \"temp\", \"rain\", \"gust\"}";
        let (days, more_days) = top.rows("days", DAYS, false, day);
        let (hours, more_hours) = top.rows("hours", HOURS, false, hour);
        Told {
            lang,
            now,
            days: days.iter().map(Span::day).collect(),
            more_days,
            hours: hours.iter().map(Span::hour).collect(),
            more_hours,
            facts: super::facts(top, FIGURES, lang),
            warnings: warnings(top, lang),
            page: top.link("url"),
            top: top.clone(),
        }
    }
}

pub(super) fn check(top: &Row<'_>) {
    let told = Told::of(top);
    // Of a list with nothing but wrong rows it was said already.
    let given = ["now", "days", "hours"]
        .into_iter()
        .any(|key| top.gives(key));
    if told.now.is_none() && told.days.is_empty() && told.hours.is_empty() && !given {
        top.problem("", "needs \"days\", \"hours\" or \"now\"");
    }
}

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    let notes = Notes::default();
    let told = Told::of(&Row::top(data, &notes));
    let lang = told.lang;
    let card = Teller {
        lang,
        snows: told
            .now
            .iter()
            .map(|now| now.look)
            .chain(told.days.iter().chain(&told.hours).map(|row| row.look))
            .any(|look| look.sky == Some(Sky::Snow)),
        over: some(told.top.line(&["place"], LABEL_CHARS))
            .or_else(|| some(line(&build.title, LABEL_CHARS)))
            .unwrap_or_else(|| lang.say(words::WEATHER).to_string()),
        suns: told
            .days
            .iter()
            .map(|day| (words::date(&day.when), day.sun))
            .filter(|(_, sun)| sun.is_given())
            .collect(),
        season: told
            .now
            .as_ref()
            .and_then(|now| now.date)
            .or_else(|| first_date(&told.days))
            .or_else(|| first_date(&told.hours)),
    };
    // Asked about tomorrow, what it is like now is not the answer, and the
    // hours are not those of today.
    let only = match told.days.as_slice() {
        [day] => Some(day),
        _ => None,
    };
    // Where the times of the hours have no date, it is that of the day.
    let day = Day {
        date: only.and_then(|only| words::date(&only.when)),
        label: only.and_then(|only| only.label.clone()),
    };
    let elsewhere = Now {
        sun: only.map(|only| only.sun).unwrap_or_default(),
        ..Now::default()
    };
    let present = told.now.as_ref();
    let is_elsewhere =
        told.days.len() < 2 && present.is_some_and(|now| is_elsewhere(now, &told.hours, &day));
    let now = present.filter(|_| !is_elsewhere).unwrap_or(&elsewhere);
    // Of the present the day still is another one.
    let today = present.and_then(|now| now.date);
    let days = card.days(told.days, told.more_days, now);
    let hours = card.hours(told.hours, told.more_hours, now, &day, today);
    let (facts, warnings) = (told.facts, told.warnings);
    if days.is_none()
        && hours.is_none()
        && facts.is_empty()
        && warnings.is_empty()
        && told.now.is_none()
    {
        return;
    }

    let (mut days, mut hours) = (days, hours);
    // Without a temperature the cover would lack its large number, which the
    // day has.
    let about_now = now.temp.is_some();
    let by_hour = days.is_none();
    let mut cover = match about_now {
        true => {
            let says_no_sky = drawn(now.look.sky).is_none();
            let mut cover = card.now(now);
            // That it is dry has no picture, but the clouds of this hour do.
            if says_no_sky {
                cover.scene = hours.as_ref().and_then(Course::scene_now);
            }
            cover
        }
        // The first point, which is then marked.
        false => days
            .as_mut()
            .or(hours.as_mut())
            .and_then(Course::lead)
            .map(|mut cover| {
                if let Some(said) = card.at_present(now, cover.title.as_deref().filter(|_| by_hour))
                {
                    cover.note = join(&[cover.note.as_deref().unwrap_or_default(), &said], " · ")
                        .map(|note| line(&note, SUBTITLE_CHARS));
                }
                // The clock says when this was the forecast for today.
                if let (Some(date), Some(clock)) = (now.date, now.clock)
                    && cover.over_note.as_deref() == Some(lang.long_day(date).as_str())
                {
                    cover.over_note =
                        Some(format!("{}, {}", lang.long_day(date), lang.clock(clock)));
                }
                cover
            })
            .or_else(|| told.now.as_ref().map(|now| card.now(now)))
            .unwrap_or_else(|| Cover {
                over: Some(card.over.clone()),
                ..Cover::default()
            }),
    };
    // A course of the one point that the cover is about has nothing to say, and
    // would send the hours of that day behind a click.
    if !about_now && days.is_some() {
        days = days.filter(|days| !days.is_one());
    } else if !about_now {
        hours = hours.filter(|hours| !hours.is_one());
    }
    let own = cover.figures.clone();
    cover.figures.extend(facts.into_iter().filter(|fact| {
        !super::repeats(
            &own,
            &fact.label,
            &fact.value,
            fact.unit.as_deref().unwrap_or_default(),
        )
    }));
    cover.figures.truncate(FIGURES);

    build.subtitle = join(
        &[
            // The card's title often is the place already.
            cover
                .over
                .as_deref()
                .filter(|over| !build.title.contains(over))
                .unwrap_or_default(),
            cover.over_note.as_deref().unwrap_or_default(),
        ],
        " · ",
    );
    build.push(Node::Cover {
        children: plain_cover(&cover),
        cover,
    });
    build.children.extend(warnings);
    match (days, hours) {
        (Some(days), Some(hours)) => {
            let hidden = [days.hidden, hours.hidden];
            // One day is little to look at without its hours.
            let open = days.is_one();
            build.push(days.node(lang));
            build.children.extend(more(lang, hidden[0]));
            let mut children = vec![hours.node(lang)];
            children.extend(more(lang, hidden[1]));
            build.push(Node::Disclosure {
                title: lang.say(words::BY_THE_HOUR).to_string(),
                open,
                children,
            });
        }
        (Some(course), None) | (None, Some(course)) => {
            let hidden = course.hidden;
            build.push(course.node(lang));
            build.children.extend(more(lang, hidden));
        }
        (None, None) => {}
    }

    let source = told.top.line(&["source"], LABEL_CHARS);
    match told.page {
        Some(url) => {
            // Where the link goes, and not where the data says it does.
            let host = sight::host_of(&url).unwrap_or_default();
            let label = match sight::names_any_host(&source) {
                true => sight::with_host("", &host),
                false => sight::with_host(
                    &some(source).unwrap_or_else(|| lang.say(words::TO_THE_PAGE).to_string()),
                    &host,
                ),
            };
            build.push(Node::Row {
                children: vec![button("page", &label, link(url))],
            });
        }
        None if !source.is_empty() => {
            build.push(note(format!("{}: {source}", lang.say(words::SOURCE))));
        }
        None => {}
    }
}

/// The first of `rows` that has a date says it.
fn first_date(rows: &[Span]) -> Option<Date> {
    rows.iter().find_map(|row| words::date(&row.when))
}

/// The day of a card about a single one.
struct Day {
    date: Option<Date>,
    label: Option<String>,
}

/// Whether the forecast is for later than `now`: for another day, and it does
/// not go on from here either, as it does shortly before midnight.
fn is_elsewhere(now: &Now, hours: &[Span], day: &Day) -> bool {
    const SOON: i64 = 120;
    const LATER: &[&str] = &["morgen", "übermorgen", "tomorrow"];
    let Some(today) = now.date else {
        return false;
    };
    let dates: Vec<Option<Date>> = hours
        .iter()
        .map(|hour| words::date(&hour.when).or(day.date))
        .collect();
    let (Some(first), Some(date)) = (hours.first(), dates.first().copied().flatten()) else {
        return match (day.date, &day.label) {
            (Some(day), _) => day != today,
            (None, Some(label)) => LATER.contains(&label.to_lowercase().as_str()),
            (None, None) => false,
        };
    };
    if dates.contains(&Some(today)) {
        return false;
    }
    let (Some(from), Some(to)) = (now.clock, Clock::of(&first.when)) else {
        return true;
    };
    let days = date.to_julian_day() - today.to_julian_day();
    let minutes = i64::from(days) * 24 * 60 + i64::from(to.minutes() - from.minutes());
    !(0..=SOON).contains(&minutes)
}

fn more(lang: Lang, hidden: usize) -> Option<Node> {
    (hidden > 0).then(|| note(lang.more(hidden)))
}

/// What the data says about now.
#[derive(Default)]
struct Now {
    time: String,
    date: Option<Date>,
    clock: Option<Clock>,
    temp: Option<f64>,
    feels: Option<f64>,
    look: Look,
    text: Option<String>,
    note: Option<String>,
    fall: Fall,
    humidity: Option<f64>,
    sun: Sun,
}

impl Now {
    fn of(now: &Row<'_>) -> Self {
        let time = now.line(&["time", "timestamp"], LABEL_CHARS);
        Now {
            date: words::date(&time),
            clock: Clock::of(&time),
            time,
            temp: now.number(&["temp", "temperature"], &TEMPERATURE),
            feels: now.number(&["feels", "feelsLike"], &TEMPERATURE),
            look: Look::of(now),
            text: some(now.line(&["text"], TITLE_CHARS)),
            note: some(now.line(&["note"], SUBTITLE_CHARS)),
            fall: Fall::of(now),
            humidity: now.number(&["humidity", "relativeHumidity"], &PERCENT),
            sun: Sun::of(now),
        }
    }
}

/// What comes down and what blows.
#[derive(Default, Clone, Copy)]
struct Fall {
    rain: Option<f64>,
    chance: Option<f64>,
    wind: Option<f64>,
    gust: Option<f64>,
}

impl Fall {
    fn of(row: &Row<'_>) -> Self {
        Fall {
            // What is less than a tenth would be a bar that says 0.
            rain: row
                .number(&["rain", "precipitation"], &RAIN)
                .map(|mm| (mm * 10.0).round() / 10.0),
            chance: row.number(&["chance", "precipitationProbability"], &PERCENT),
            wind: row.number(&["wind", "windSpeed", "windSpeedKmh"], &WIND),
            gust: row.number(&["gust", "gusts", "windGustSpeed", "windGustKmh"], &WIND),
        }
    }

    fn chance(self, lang: Lang) -> Option<Figure> {
        let chance = lang.decimal(self.chance?, 0);
        Some(figure(lang.say(words::CHANCE), chance, "%"))
    }
}

/// A day or an hour of the data.
struct Span {
    label: Option<String>,
    /// As it is written: the date of a day, the time of an hour.
    when: String,
    look: Look,
    low: Option<f64>,
    high: Option<f64>,
    fall: Fall,
    text: Option<String>,
    sun: Sun,
}

impl Span {
    fn day(row: &Row<'_>) -> Self {
        let label = some(row.line(&["label"], LABEL_CHARS));
        let when = row.line(&["date"], LABEL_CHARS);
        if label.is_none() && when.is_empty() {
            row.problem("", "needs \"date\", like 2026-12-28");
        }
        if words::no_date(&when) {
            row.problem("date", "must be a day that there is, like 2026-12-28");
        }
        // `"date": "Dienstag"` is a name for the day.
        let label = label.or_else(|| some(when.clone()).filter(|day| words::date(day).is_none()));
        Span {
            label,
            when,
            look: Look::of(row),
            low: row.number(&["min", "low"], &TEMPERATURE),
            // One number for the day is what it gets to.
            high: row.number(&["max", "high", "temp", "temperature"], &TEMPERATURE),
            fall: Fall::of(row),
            text: some(row.line(&["text"], TITLE_CHARS)),
            sun: Sun::of(row),
        }
    }

    fn hour(row: &Row<'_>) -> Self {
        let when = row.line(&["time", "timestamp"], LABEL_CHARS);
        if when.is_empty() {
            row.problem("", "needs \"time\", like 15:00");
        }
        Span {
            label: None,
            when,
            look: Look::of(row),
            low: None,
            high: row.number(&["temp", "temperature"], &TEMPERATURE),
            fall: Fall::of(row),
            text: some(row.line(&["text"], TITLE_CHARS)),
            sun: Sun::default(),
        }
    }
}

/// When the sun is up.
#[derive(Default, Clone, Copy)]
struct Sun {
    rise: Option<Clock>,
    set: Option<Clock>,
}

/// How light it is.
#[derive(Clone, Copy, PartialEq)]
enum Light {
    Day,
    /// Around sunrise and sunset.
    Dusk,
    Night,
}

impl Sun {
    fn of(row: &Row<'_>) -> Self {
        let clock = |key| {
            let written = row.line(&[key], LABEL_CHARS);
            if says_nothing(&written) {
                return None;
            }
            let clock = Clock::of(&written);
            if clock.is_none() {
                row.problem(key, "must be a time, like 08:37");
            }
            clock
        };
        Sun {
            rise: clock("sunrise"),
            set: clock("sunset"),
        }
    }

    fn is_given(self) -> bool {
        self.rise.is_some() || self.set.is_some()
    }

    /// Where the data does not say when the sun rises or sets, the `date` does,
    /// and close to that it counts as dark.
    fn light(self, clock: Clock, date: Option<Date>) -> Light {
        let now = clock.minutes();
        let (rise, set) = (self.rise.map(Clock::minutes), self.set.map(Clock::minutes));
        if [rise, set]
            .into_iter()
            .flatten()
            .any(|at| (now - at).abs() <= 30)
        {
            return Light::Dusk;
        }
        let (from, to) = daylight(date);
        match (rise.unwrap_or(from)..=set.unwrap_or(to)).contains(&now) {
            true => Light::Day,
            false => Light::Night,
        }
    }

    fn figure(self, lang: Lang) -> Option<Figure> {
        match (self.rise, self.set) {
            (Some(rise), Some(set)) => Some(figure(
                lang.say(words::SUN),
                format!("{}–{}", rise.full(), set.full()),
                "",
            )),
            (Some(rise), None) => Some(figure(lang.say(words::SUNRISE), rise.full(), "")),
            (None, Some(set)) => Some(figure(lang.say(words::SUNSET), set.full(), "")),
            (None, None) => None,
        }
    }
}

/// The minutes of the day between which it is light: in the middle of Germany
/// on `date`. Without one it is dark only when it is in any month, because the
/// evening may be one in summer. Only for pictures, never to be shown as a time.
fn daylight(date: Option<Date>) -> (i32, i32) {
    /// So long after sunrise and before sunset it still counts as dark.
    const EDGE: f64 = 30.0;
    const NORTH: f64 = 50.0;
    /// When the sun is highest at 10 degrees east, in winter time.
    const NOON: f64 = 12.0 * 60.0 + 20.0;
    let Some(date) = date else {
        return (5 * 60 + 1, 22 * 60 - 1);
    };
    let year = std::f64::consts::TAU * (f64::from(date.ordinal()) - 81.0) / 365.0;
    let tilt = (23.44 * year.sin()).to_radians();
    // The sun is not highest at the same time all year.
    let early = 9.87 * (2.0 * year).sin() - 7.53 * year.cos() - 1.5 * year.sin();
    let north = NORTH.to_radians();
    // Half of the day, as an angle: the upper edge of the sun is seen a little
    // before the sun is there.
    let half =
        ((-0.833_f64).to_radians().sin() - north.sin() * tilt.sin()) / (north.cos() * tilt.cos());
    let half = half.clamp(-1.0, 1.0).acos().to_degrees() * 4.0;
    let noon = NOON - early + if is_summer_time(date) { 60.0 } else { 0.0 };
    ((noon - half + EDGE) as i32, (noon + half - EDGE) as i32)
}

/// From the last Sunday in March to the last in October.
fn is_summer_time(date: Date) -> bool {
    // The last Sunday of a month with 31 days is among its last seven.
    let sunday = date.day() + 7 - date.weekday().number_days_from_sunday();
    match date.month() {
        Month::March => sunday > 31,
        Month::October => sunday <= 31,
        month => (Month::April..=Month::September).contains(&month),
    }
}

/// The words for `sky` that Computer is told of. Whether it is night, the
/// time says.
pub(super) const SKIES: &[(&str, Sky)] = &[
    ("sun", Sky::Sun),
    ("partly", Sky::Partly),
    ("cloud", Sky::Cloud),
    ("fog", Sky::Fog),
    ("drizzle", Sky::Drizzle),
    ("rain", Sky::Rain),
    ("downpour", Sky::Downpour),
    ("sleet", Sky::Sleet),
    ("snow", Sky::Snow),
    ("thunder", Sky::Thunder),
    ("wind", Sky::Wind),
];

/// Parts of other words for it, as forecasts have them in English and German.
/// The first that is found counts, so what matters more comes first: "rain
/// with thunder" is a thunderstorm.
const LIKE: &[(&str, Sky)] = &[
    ("thunder", Sky::Thunder),
    ("lightning", Sky::Thunder),
    ("gewitter", Sky::Thunder),
    ("sleet", Sky::Sleet),
    ("schneeregen", Sky::Sleet),
    ("freezing rain", Sky::Sleet),
    ("hail", Sky::Sleet),
    ("hagel", Sky::Sleet),
    ("graupel", Sky::Sleet),
    ("snow", Sky::Snow),
    ("schnee", Sky::Snow),
    ("drizzle", Sky::Drizzle),
    ("niesel", Sky::Drizzle),
    ("sprühregen", Sky::Drizzle),
    ("light rain", Sky::Drizzle),
    ("downpour", Sky::Downpour),
    ("heavy rain", Sky::Downpour),
    ("starkregen", Sky::Downpour),
    ("rain", Sky::Rain),
    ("shower", Sky::Rain),
    ("regen", Sky::Rain),
    ("schauer", Sky::Rain),
    ("fog", Sky::Fog),
    ("mist", Sky::Fog),
    ("haz", Sky::Fog),
    ("nebel", Sky::Fog),
    ("dunst", Sky::Fog),
    ("partly", Sky::Partly),
    ("partially", Sky::Partly),
    ("mostly sun", Sky::Partly),
    ("mostly clear", Sky::Partly),
    ("few clouds", Sky::Partly),
    ("scattered", Sky::Partly),
    ("teils", Sky::Partly),
    ("teilweise", Sky::Partly),
    ("leicht bewölkt", Sky::Partly),
    ("heiter", Sky::Partly),
    ("cloud", Sky::Cloud),
    ("overcast", Sky::Cloud),
    ("wolk", Sky::Cloud),
    ("wölk", Sky::Cloud),
    ("bedeckt", Sky::Cloud),
    ("storm", Sky::Wind),
    ("sturm", Sky::Wind),
    ("wind", Sky::Wind),
    ("sun", Sky::Sun),
    ("sonn", Sky::Sun),
    ("clear", Sky::Sun),
    ("klar", Sky::Sun),
    ("night", Sky::Night),
    ("moon", Sky::Night),
    ("dry", Sky::None),
    ("trocken", Sky::None),
];

/// The codes of the World Meteorological Organization, as free forecasts give
/// them in the place of a word.
fn coded(code: f64) -> Option<Sky> {
    // As a whole number, "NaN" would be the code for sun.
    if code.fract() != 0.0 {
        return None;
    }
    Some(match code as i64 {
        0 => Sky::Sun,
        1 | 2 => Sky::Partly,
        3 => Sky::Cloud,
        45 | 48 => Sky::Fog,
        51 | 53 | 55 => Sky::Drizzle,
        61 | 63 | 80 | 81 => Sky::Rain,
        65 | 82 => Sky::Downpour,
        56 | 57 | 66 | 67 => Sky::Sleet,
        71 | 73 | 75 | 77 | 85 | 86 => Sky::Snow,
        95 | 96 | 99 => Sky::Thunder,
        _ => return None,
    })
}

/// What the sky of a row looks like.
#[derive(Default, Clone, Copy)]
struct Look {
    /// [`Sky::None`] if the forecast says no more than that it is dry.
    sky: Option<Sky>,
    /// Some words for the sky say it, like `clear-night`.
    light: Option<Light>,
}

impl Look {
    /// `icon` and `condition` are what Bright Sky calls it, the service that
    /// Computer has a tool for. Its condition `dry` leaves the clouds open.
    fn of(row: &Row<'_>) -> Self {
        let mut look = Look::default();
        for key in ["sky", "icon", "condition"] {
            let word = row.obj.text(key).to_lowercase().replace(['-', '_'], " ");
            if says_nothing(&word) {
                continue;
            }
            let Some(sky) = sky(&word) else {
                row.problem(key, format!("must be one of {}", super::sky_words()));
                continue;
            };
            look.sky = Some(sky);
            look.light = word.split_whitespace().find_map(|part| match part {
                "day" => Some(Light::Day),
                "night" | "nacht" | "nachts" => Some(Light::Night),
                _ => None,
            });
            if sky != Sky::None {
                break;
            }
        }
        look
    }

    /// Whether this hour keeps its look beside that of `now`. That it is dry
    /// says nothing of the clouds, which the hour may have.
    fn stays(self, now: Look) -> bool {
        let is_dry = matches!(
            self.sky,
            Some(Sky::Sun | Sky::Partly | Sky::Cloud | Sky::Fog | Sky::Wind | Sky::Night)
        );
        match now.sky {
            None => true,
            Some(Sky::None) => is_dry,
            Some(_) => false,
        }
    }

    /// What the word says counts more than an estimate, which never is dusk. A
    /// sunset that the data has is the better picture.
    fn light(self, clock: Light) -> Light {
        match clock {
            Light::Dusk => clock,
            _ => self.light.unwrap_or(clock),
        }
    }
}

fn sky(word: &str) -> Option<Sky> {
    if let Ok(code) = word.parse::<f64>() {
        return coded(code);
    }
    // `kein Regen` and `windstill` name what there is not.
    let (mut left, mut without) = (Vec::new(), false);
    let mut parts = word.split_whitespace();
    while let Some(part) = parts.next() {
        match part {
            "kein" | "keine" | "ohne" | "no" | "not" | "without" => {
                parts.next();
                without = true;
            }
            "windless" | "calm" => without = true,
            part if part.starts_with("windstill") => without = true,
            part => left.push(part),
        }
    }
    let word = left.join(" ");
    SKIES
        .iter()
        .find(|(name, _)| *name == word)
        .or_else(|| LIKE.iter().find(|(part, _)| word.contains(part)))
        .map(|(_, sky)| *sky)
        .or(without.then_some(Sky::None))
}

/// The sky as it is drawn at that time of day.
fn at(sky: Sky, light: Light) -> Sky {
    match (sky, light) {
        (Sky::Sun, Light::Night) => Sky::Night,
        (Sky::Partly, Light::Night) => Sky::PartlyNight,
        (sky, _) => sky,
    }
}

/// `snow`: whether snow lies there, as far as the data tells.
fn scene(sky: Sky, light: Light, snow: bool) -> Option<Scene> {
    Some(match (at(sky, light), light) {
        (Sky::Sun | Sky::Partly, Light::Dusk) => Scene::Dusk,
        (Sky::Sun | Sky::Partly, Light::Day) if snow => Scene::SnowSun,
        (Sky::Night, _) => Scene::Night,
        (Sky::PartlyNight, _) | (Sky::Cloud | Sky::Wind, Light::Night) => Scene::CloudNight,
        (Sky::Drizzle | Sky::Rain | Sky::Downpour, Light::Night) => Scene::RainNight,
        (Sky::Fog, Light::Night) => Scene::FogNight,
        (Sky::Sleet | Sky::Snow, Light::Night) => Scene::SnowNight,
        (Sky::Sun, _) => Scene::Sun,
        (Sky::Partly, _) => Scene::Partly,
        (Sky::Fog, _) => Scene::Fog,
        (Sky::Drizzle, _) => Scene::Drizzle,
        (Sky::Rain, _) => Scene::Rain,
        (Sky::Cloud, _) => Scene::Cloud,
        (Sky::Downpour | Sky::Wind, _) => Scene::Gale,
        (Sky::Sleet | Sky::Snow, _) => Scene::Snow,
        (Sky::Thunder, _) => Scene::Storm,
        (Sky::None, _) => return None,
    })
}

/// The sky of a point, if it has a picture.
fn drawn(sky: Option<Sky>) -> Option<Sky> {
    sky.filter(|sky| *sky != Sky::None)
}

/// What a sky is called, for a point that has no words of its own.
fn called(sky: Sky, lang: Lang) -> String {
    let word = match sky {
        Sky::Sun => ("Sunny", "Sonnig"),
        Sky::Partly => ("Partly cloudy", "Teils bewölkt"),
        Sky::Cloud => ("Cloudy", "Bewölkt"),
        Sky::Fog => ("Fog", "Nebel"),
        Sky::Drizzle => ("Drizzle", "Nieselregen"),
        Sky::Rain => ("Rain", "Regen"),
        Sky::Downpour => ("Heavy rain", "Starkregen"),
        Sky::Sleet => ("Sleet", "Schneeregen"),
        Sky::Snow => ("Snow", "Schnee"),
        Sky::Thunder => ("Thunderstorm", "Gewitter"),
        Sky::Wind => ("Windy", "Windig"),
        Sky::Night => ("Clear", "Klar"),
        Sky::PartlyNight => ("Partly clear", "Teils klar"),
        Sky::None => ("Dry", "Trocken"),
    };
    lang.say(word).to_string()
}

fn figure(label: &str, value: String, unit: &str) -> Figure {
    Figure {
        label: label.to_string(),
        value,
        unit: some(unit.to_string()),
    }
}

fn degrees(lang: Lang, value: f64) -> String {
    format!("{}°", lang.decimal(value, 0))
}

fn whole(value: f64) -> i32 {
    // `as` saturates.
    value.round() as i32
}

fn wind(lang: Lang, wind: Option<f64>, gust: Option<f64>) -> Option<Figure> {
    let say = |value| lang.decimal(value, 0);
    Some(match (wind, gust) {
        (Some(wind), Some(gust)) => figure(
            lang.say(words::WIND_AND_GUSTS),
            format!("{} / {}", say(wind), say(gust)),
            "km/h",
        ),
        (Some(wind), None) => figure(lang.say(words::WIND), say(wind), "km/h"),
        (None, Some(gust)) => figure(lang.say(words::GUSTS), say(gust), "km/h"),
        (None, None) => return None,
    })
}

/// Whether `text` says as a whole that there is no warning. In doubt it is one.
fn says_no_warning(text: &str) -> bool {
    const NONE: &[&str] = &["kein", "keine", "keinerlei", "no"];
    const KINDS: &[&str] = &[
        "aktuelle",
        "aktuellen",
        "amtliche",
        "amtlichen",
        "aktive",
        "aktiven",
        "active",
        "current",
        "official",
        "weather",
    ];
    const WARNINGS: &[&str] = &[
        "warnung",
        "warnungen",
        "wetterwarnung",
        "wetterwarnungen",
        "unwetterwarnung",
        "unwetterwarnungen",
        "warning",
        "warnings",
        "alert",
        "alerts",
    ];
    let text = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    match text.split_whitespace().collect::<Vec<_>>().as_slice() {
        [first, between @ .., last] => {
            NONE.contains(first)
                && WARNINGS.contains(last)
                && between.iter().all(|word| KINDS.contains(word))
        }
        _ => false,
    }
}

/// The lowest level is that there is no warning.
fn is_no_level(text: &str) -> bool {
    is_none(text) || matches!(text.trim().to_lowercase().as_str(), "0" | "grün" | "green")
}

/// `none`, `false` and the like in the place of a text.
fn is_none(text: &str) -> bool {
    let text = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    says_nothing(&text)
        || matches!(
            text.as_str(),
            "no" | "nein" | "false" | "nichts" | "nothing" | "kein" | "keine" | "keins"
        )
}

fn warnings(data: &Row<'_>, lang: Lang) -> Vec<Node> {
    let rows: &[Value] = match data.obj.get("warning") {
        Some(Value::Array(rows)) => rows,
        Some(row) => std::slice::from_ref(row),
        None => &[],
    };
    let mut nodes: Vec<Node> = rows
        .iter()
        .filter(|row| !matches!(row, Value::Null | Value::Bool(false)))
        .filter_map(|row| {
            let of = Obj::of(row);
            let title = match row {
                Value::String(title) => title.clone(),
                _ => of.text("title"),
            };
            let given = !title.is_empty();
            let is_nothing = |text: &str| is_none(text) || says_no_warning(text);
            let untitled = is_nothing(&title);
            if given && untitled && is_nothing(&of.text("text")) && is_no_level(&of.text("level")) {
                return None;
            }
            // What it is about may stand in the text or the level alone.
            let title = match untitled {
                true => String::new(),
                false => line(&title, TITLE_CHARS),
            };
            let words = para(&of.text("text"), SUBTITLE_CHARS - LABEL_CHARS - 3);
            let level = line(&of.text("level"), LABEL_CHARS - 10);
            // A number alone says nothing.
            let level = match level.starts_with(|ch: char| ch.is_ascii_digit()) {
                true => format!("{} {level}", lang.say(words::LEVEL)),
                false => level,
            };
            let words = match untitled && is_nothing(&words) {
                true => String::new(),
                false => words,
            };
            let (title, words, level) = match (title.is_empty(), words.is_empty()) {
                (true, true) if given => {
                    let stage = lang.say(words::LEVEL);
                    let named = level.starts_with(stage);
                    let title = if named {
                        level
                    } else {
                        format!("{stage} {level}")
                    };
                    (title, String::new(), String::new())
                }
                (true, _) => (line(&words, TITLE_CHARS), String::new(), level),
                (false, _) => (title, words, level),
            };
            if title.is_empty() {
                data.problem("warning", "needs \"title\"");
            }
            (!title.is_empty()).then(|| {
                Item {
                    title,
                    subtitle: join(&[&words, &level], " · "),
                    icon: Some(Icon::Warning),
                    tone: Tone::Bad,
                    ..Item::default()
                }
                .node()
            })
        })
        .collect();
    let hidden = nodes.len().saturating_sub(WARNINGS);
    nodes.truncate(WARNINGS);
    nodes.extend(more(lang, hidden));
    nodes
}

/// A course before it is an element.
struct Course {
    per: Per,
    points: Vec<Point>,
    /// The words of each point for a host without this element.
    plain: Vec<Node>,
    current: Option<u32>,
    amount_label: String,
    /// Nothing falls at any time, and the data says so for all of them.
    dry: bool,
    hidden: usize,
}

impl Course {
    /// The picture of the point that is marked as now.
    fn scene_now(&self) -> Option<Scene> {
        self.points
            .get(self.current? as usize)?
            .cover
            .as_ref()?
            .scene
    }

    /// The cover of the point that is now, or of the first. It becomes the
    /// card's.
    fn lead(&mut self) -> Option<Cover> {
        let at = *self.current.get_or_insert(0);
        self.points.get_mut(at as usize)?.cover.take()
    }

    /// Whether there is nothing to compare: the card's cover says it all.
    fn is_one(&self) -> bool {
        self.points.len() == 1 && self.hidden == 0
    }

    fn node(mut self, lang: Lang) -> Node {
        if let Some(current) = self.current
            && let Some(point) = self.points.get_mut(current as usize)
        {
            point.cover = None;
        }
        let has = |of: fn(&Point) -> bool| self.points.iter().any(of);
        let amounts = has(|point| point.amount.is_some());
        let extras = has(|point| point.extra.is_some());
        let mut children = vec![list(self.plain)];
        if self.dry {
            children.push(note(lang.say(words::NO_RAIN)));
        }
        Node::Course {
            per: Some(self.per),
            amount_label: amounts.then_some(self.amount_label),
            extra_label: extras.then(|| lang.say(words::GUSTS_LABEL).to_string()),
            current: self.current,
            points: self.points,
            children,
        }
    }
}

/// Gives the rain of `points` as bars. All dry, there is no such row.
fn bars(points: &mut [Point], rain: &[Option<f64>], full: f64, lang: Lang) -> bool {
    let most = rain.iter().flatten().copied().fold(0.0, f64::max);
    if most <= 0.0 {
        return !rain.is_empty() && rain.iter().all(Option::is_some);
    }
    let full = most.max(full);
    for (point, rain) in points.iter_mut().zip(rain) {
        let Some(rain) = *rain else { continue };
        let bar = match rain > 0.0 {
            true => (rain / full * 1000.0).clamp(LEAST_BAR, 1000.0),
            false => 0.0,
        };
        point.amount = Some(bar.round() as u32);
        point.amount_text = Some(lang.decimal(rain, 1));
    }
    false
}

/// A point in a row, for a host that has no courses.
fn plain_point(point: &Point, words: &[Option<String>], temp: Option<String>) -> Node {
    let words: Vec<&str> = words.iter().flatten().map(String::as_str).collect();
    Item {
        title: point.label.clone(),
        subtitle: join(&words, " · ").map(|text| line(&text, SUBTITLE_CHARS)),
        meta: temp,
        tone: point.tone,
        ..Item::default()
    }
    .node()
}

/// What all covers and rows of a card have in common.
struct Teller {
    lang: Lang,
    /// Above the large number: the place.
    over: String,
    /// When the sun is up on the days that have it.
    suns: Vec<(Option<Date>, Sun)>,
    /// A day of the card, for the time of the year.
    season: Option<Date>,
    /// Whether it snows at some time in the data.
    snows: bool,
}

impl Teller {
    /// The picture of a sky. That of snow in the sun only where there is snow
    /// and it stays: a clear day with frost alone has none.
    fn scene(&self, sky: Option<Sky>, light: Light, temp: Option<f64>) -> Option<Scene> {
        let freezes = temp.is_some_and(|temp| temp.round() <= 0.0);
        scene(sky?, light, self.snows && freezes)
    }

    /// How light it is at `clock` on `date`. `sun` is what the row itself or
    /// the present says of it. That of another day of the card is as good.
    fn light(&self, sun: Sun, clock: Clock, date: Option<Date>) -> Light {
        let of_date = self
            .suns
            .iter()
            .find(|(day, _)| date.is_some() && *day == date);
        let sun = match (sun.is_given(), of_date.or(self.suns.first())) {
            (false, Some((_, other))) => *other,
            _ => sun,
        };
        sun.light(clock, date.or(self.season))
    }

    fn now(&self, now: &Now) -> Cover {
        let lang = self.lang;
        let light = now
            .clock
            .map_or(Light::Day, |clock| self.light(now.sun, clock, now.date));
        let light = now.look.light(light);
        let sky = now.look.sky;
        let feels = now
            .feels
            .map(|feels| format!("{} {}", lang.say(words::FEELS), degrees(lang, feels)));
        // Where a note takes its place, it is one of the figures.
        let feels_figure = match (&now.note, now.feels) {
            (Some(_), Some(feels)) => Some(figure(
                lang.say(words::FEELS_FIGURE),
                lang.decimal(feels, 0),
                "°C",
            )),
            _ => None,
        };
        let rain = now
            .fall
            .rain
            .map(|rain| figure(lang.say(words::RAIN_TODAY), lang.decimal(rain, 1), "mm"));
        let humidity = now
            .humidity
            .map(|humidity| figure(lang.say(words::HUMIDITY), lang.decimal(humidity, 0), "%"));
        // A time that can be read is written the same way everywhere.
        let time = match now.clock {
            Some(clock) => Some(format!("{}, {}", lang.say(words::NOW), lang.clock(clock))),
            None => some(now.time.clone()),
        };
        Cover {
            scene: self.scene(sky, light, now.temp),
            over: Some(self.over.clone()),
            over_note: time,
            figure: now.temp.map(|temp| degrees(lang, temp)),
            title: now
                .text
                .clone()
                .or_else(|| Some(called(at(sky?, light), lang))),
            note: now.note.clone().or(feels),
            figures: [
                feels_figure,
                rain,
                now.fall.chance(lang),
                wind(lang, now.fall.wind, now.fall.gust),
                humidity,
                now.sun.figure(lang),
            ]
            .into_iter()
            .flatten()
            .collect(),
            ..Cover::default()
        }
    }

    /// In one line what is known of now, for a cover that is about the day or
    /// about this hour, whose title it `has` already.
    fn at_present(&self, now: &Now, has: Option<&str>) -> Option<String> {
        let cover = self.now(now);
        let title = cover.title.filter(|title| has != Some(title.as_str()));
        let mut all: Vec<String> = [title, cover.note].into_iter().flatten().collect();
        all.extend(cover.figures.into_iter().filter_map(|of| said(Some(of))));
        // When the sun sets is no news of this minute, and the day has it.
        let sun = now.sun.figure(self.lang).and_then(|of| said(Some(of)));
        all.retain(|text| Some(text) != sun.as_ref());
        (!all.is_empty()).then(|| format!("{}: {}", self.lang.say(words::NOW), all.join(", ")))
    }

    fn days(&self, rows: Vec<Span>, hidden: usize, now: &Now) -> Option<Course> {
        let lang = self.lang;
        let (mut points, mut plain, mut rain) = (Vec::new(), Vec::new(), Vec::new());
        let (mut current, mut snows) = (None, false);
        for row in rows {
            let date = words::date(&row.when);
            let label = row.label;
            let today = match (date, now.date) {
                (Some(date), Some(now)) => date == now,
                _ => label
                    .as_deref()
                    .is_some_and(|label| label.eq_ignore_ascii_case(lang.say(words::TODAY))),
            };
            if today && current.is_none() {
                current = Some(points.len() as u32);
            }
            let named = label.clone();
            let label = match (label, date) {
                (Some(label), _) => label,
                (None, _) if today => lang.say(words::TODAY).to_string(),
                (None, Some(date)) => lang.short_day(date),
                // Not a date that can be read: as it is written.
                (None, None) => some(row.when).unwrap_or_else(|| "–".to_string()),
            };
            let (mut low, mut high) = (row.low, row.high);
            if let (Some(a), Some(b)) = (low, high)
                && a > b
            {
                (low, high) = (Some(b), Some(a));
            }
            let sky = row.look.sky.map(|sky| match sky {
                // A whole day is not a night.
                Sky::Night => Sky::Sun,
                Sky::PartlyNight => Sky::Partly,
                sky => sky,
            });
            snows |= matches!(sky, Some(Sky::Snow | Sky::Sleet));
            let (fallen, gust) = (row.fall.rain, row.fall.gust);
            let chance = row.fall.chance(lang);
            let says = row.text.or_else(|| Some(called(sky?, lang)));
            let falls = match sky {
                Some(Sky::Snow | Sky::Sleet) => words::PRECIPITATION,
                _ => words::RAIN,
            };
            let falls = fallen.map(|mm| figure(lang.say(falls), lang.decimal(mm, 1), "mm"));
            let wind = wind(lang, row.fall.wind, gust);
            let sun = row.sun.figure(lang);
            let point = Point {
                label,
                sky: drawn(sky),
                low: low.map(whole),
                high: high.map(whole),
                extra: gust.map(|gust| lang.decimal(gust, 0)),
                tone: danger(gust),
                cover: Some(Cover {
                    scene: self.scene(sky, Light::Day, high.or(low)),
                    over: Some(self.over.clone()),
                    over_note: date.map(|date| lang.long_day(date)).or(named),
                    figure: high.map(|high| degrees(lang, high)),
                    title: says.clone(),
                    // The high is the large number. No need to say either of
                    // them twice.
                    note: low
                        .filter(|low| high != Some(*low))
                        .map(|low| format!("{} {}°", lang.say(words::LOW), lang.decimal(low, 1))),
                    figures: [falls.clone(), chance.clone(), wind.clone(), sun.clone()]
                        .into_iter()
                        .flatten()
                        .collect(),
                    ..Cover::default()
                }),
                ..Point::default()
            };
            let temp = match (low, high) {
                (Some(low), Some(high)) => {
                    let to = lang.say(("to", "bis"));
                    Some(format!(
                        "{}° {to} {}°",
                        lang.decimal(low, 1),
                        lang.decimal(high, 1)
                    ))
                }
                (low, high) => low.or(high).map(|one| format!("{}°", lang.decimal(one, 1))),
            };
            plain.push(plain_point(
                &point,
                &[says, said(falls), said(chance), said(wind), said(sun)],
                temp,
            ));
            points.push(point);
            rain.push(fallen);
        }
        if points.is_empty() {
            return None;
        }
        let dry = bars(&mut points, &rain, FULL_DAY_MM, lang);
        let per = Per::Day;
        let what = if snows {
            words::PRECIPITATION
        } else {
            words::RAIN
        };
        Some(Course {
            per,
            points,
            plain,
            current,
            amount_label: format!("{} {}", lang.say(what), lang.say(words::IN_MM)),
            dry,
            hidden,
        })
    }

    /// `day` is that of a card about a single one, and `today` that of the
    /// present, also if the card is not about it.
    fn hours(
        &self,
        rows: Vec<Span>,
        hidden: usize,
        now: &Now,
        day: &Day,
        today: Option<Date>,
    ) -> Option<Course> {
        let lang = self.lang;
        let (mut points, mut plain, mut rain) = (Vec::new(), Vec::new(), Vec::new());
        let (mut current, mut snows) = (None, false);
        for row in rows {
            let time = row.when;
            let clock = Clock::of(&time);
            // Only the first can be this hour: it comes again a day later.
            let date = words::date(&time).or(day.date);
            let is_now = points.is_empty()
                && (time.eq_ignore_ascii_case(lang.say(words::NOW))
                    || matches!((clock, now.clock), (Some(a), Some(b)) if a.hour == b.hour))
                && date.is_none_or(|date| today.is_none_or(|today| today == date));
            // Which day it is, unless it is today.
            let name = match date {
                Some(date) if today == Some(date) => None,
                Some(date) => Some(lang.weekday(date).to_string()),
                None => day
                    .label
                    .clone()
                    .filter(|label| !label.eq_ignore_ascii_case(lang.say(words::TODAY))),
            };
            if is_now {
                current = Some(0);
            }
            let clock = clock.or(now.clock.filter(|_| is_now));
            let light = clock.map_or(Light::Day, |clock| self.light(now.sun, clock, date));
            // What falls in this hour is of the hour.
            let falls = match row.look.sky {
                Some(Sky::Snow | Sky::Sleet) => {
                    snows = true;
                    words::PRECIPITATION
                }
                _ => words::RAIN,
            };
            // The first one says what the head says.
            let temp = now.temp.filter(|_| is_now).or(row.high);
            let (look, text) = match (is_now, row.look.stays(now.look)) {
                (false, _) => (row.look, row.text),
                // The words go with the sky.
                (true, true) => (row.look, row.text.or_else(|| now.text.clone())),
                (true, false) => (now.look, now.text.clone()),
            };
            let light = look.light(light);
            let sky = look.sky;
            let (fallen, gust) = (row.fall.rain, row.fall.gust);
            let chance = row.fall.chance(lang);
            let says = text.or_else(|| Some(called(at(sky?, light), lang)));
            let falls = fallen.map(|mm| figure(lang.say(falls), lang.decimal(mm, 1), "mm/h"));
            let wind = wind(lang, row.fall.wind, gust);
            let point = Point {
                label: match (is_now, clock) {
                    (true, _) => lang.say(words::NOW).to_string(),
                    (_, Some(clock)) => clock.short(),
                    (_, None) => some(time.clone()).unwrap_or_else(|| "–".to_string()),
                },
                sky: drawn(sky.map(|sky| at(sky, light))),
                high: temp.map(whole),
                extra: gust.map(|gust| lang.decimal(gust, 0)),
                tone: danger(gust),
                cover: Some(Cover {
                    scene: self.scene(sky, light, temp),
                    over: Some(self.over.clone()),
                    over_note: match clock {
                        Some(clock) => Some(match name {
                            Some(name) => format!("{name}, {}", lang.clock(clock)),
                            None => format!("{} {}", lang.say(("At", "Um")), lang.clock(clock)),
                        }),
                        None => some(time),
                    },
                    figure: temp.map(|temp| degrees(lang, temp)),
                    title: says.clone(),
                    figures: [falls.clone(), chance.clone(), wind.clone()]
                        .into_iter()
                        .flatten()
                        .collect(),
                    ..Cover::default()
                }),
                ..Point::default()
            };
            let falls = falls.filter(|_| fallen != Some(0.0));
            plain.push(plain_point(
                &point,
                &[says, said(falls), said(chance), said(wind)],
                temp.map(|temp| format!("{}°", lang.decimal(temp, 1))),
            ));
            points.push(point);
            rain.push(fallen);
        }
        if points.is_empty() {
            return None;
        }
        let dry = bars(&mut points, &rain, FULL_HOUR_MM, lang);
        let per = Per::Hour;
        let what = if snows {
            words::PRECIPITATION
        } else {
            words::RAIN
        };
        Some(Course {
            per,
            points,
            plain,
            current,
            amount_label: format!("{} {}", lang.say(what), lang.say(words::IN_MM_HOURLY)),
            dry,
            hidden,
        })
    }
}

fn danger(gust: Option<f64>) -> Tone {
    match gust {
        Some(gust) if gust >= DANGEROUS_GUST => Tone::Bad,
        _ => Tone::Neutral,
    }
}

/// `Regen 10,3 mm`
fn said(figure: Option<Figure>) -> Option<String> {
    figure.map(|of| {
        let unit = of.unit.unwrap_or_default();
        format!("{} {} {unit}", of.label, of.value)
            .trim_end()
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::super::tree::Card;
    use super::super::super::{Ctx, check_data, expand, ignored};
    use super::super::CardState;
    use super::*;

    fn card(data: &Value) -> Card {
        let ctx = Ctx {
            state: CardState::Active,
            automated: false,
            enacts_plan: false,
        };
        expand("weather", "Weather", data, ctx).card
    }

    fn points(data: &Value) -> Vec<Point> {
        let mut found = Vec::new();
        card(data).walk(&mut |node| {
            if let Node::Course { points, .. } = node {
                found.extend(points.clone());
            }
        });
        found
    }

    fn cover(data: &Value) -> Cover {
        match card(data).children.remove(0) {
            Node::Cover { cover, .. } => cover,
            other => panic!("{other:?}"),
        }
    }

    fn why(data: Value) -> String {
        check_data("weather", &data).unwrap_err().to_string()
    }

    /// The first call has to do, also that of the quick model.
    #[test]
    fn what_is_clear_is_taken_however_it_is_written() {
        let strict = json!({"days": [{"date": "2026-12-28", "sky": "rain", "min": -1.5, "max": 7.3,
            "rain": 4.5, "gust": 40, "wind": 20, "chance": 80}, {"date": "2026-12-29", "max": 5}]});
        let loose = json!({"days": [{"date": "2026-12-28T00:00", "sky": "Rain showers", "low": "−1,5 °C",
            "high": "7.3°", "precipitation": "4,5 mm", "gusts": "40 km/h", "wind": "20", "chance": "80 %"},
            {"date": "2026-12-29", "temp": "5", "rain": "n/a", "gust": null, "sky": "-"}]});
        for data in [&strict, &loose] {
            assert_eq!(check_data("weather", data), Ok(()));
            assert_eq!(ignored("weather", data), None);
        }
        assert_eq!(card(&loose), card(&strict));
        assert_eq!(points(&strict)[1].high, Some(5));
    }

    #[test]
    fn everything_that_is_wrong_is_said_in_one_go() {
        let data = json!({
            "now": {"temp": "45 °F", "sky": "purple", "sunrise": "early"},
            "days": [{"max": 72}, "Monday", {"date": "2026-12-28", "gust": "20-30 km/h", "rain": -1}],
            "url": "http://example.org",
        });
        assert_eq!(
            why(data),
            "now.temp: must be one number in °C\n\
             now.sky: must be one of sun, partly, cloud, fog, drizzle, rain, downpour, sleet, snow, thunder, wind\n\
             now.sunrise: must be a time, like 08:37\n\
             days[1]: must be an object like {\"date\", \"sky\", \"min\", \"max\", \"rain\", \"gust\"}\n\
             days[0]: needs \"date\", like 2026-12-28\n\
             days[0].max: must be in °C, from -90 to 60\n\
             days[2].rain: must be in mm, from 0 to 2000\n\
             days[2].gust: must be one number in km/h\n\
             (and 1 more)"
        );
        assert_eq!(why(json!({})), "needs \"days\", \"hours\" or \"now\"");
        assert_eq!(
            why(json!({"days": "sunny"})),
            "days: must be a list of objects like {\"date\", \"sky\", \"min\", \"max\", \"rain\", \"gust\"}"
        );
        assert_eq!(
            why(json!({"days": []})).lines().count(),
            1,
            "an empty list is no forecast"
        );
    }

    #[test]
    fn the_words_of_forecasts_are_understood() {
        let sky = |word: Value| {
            points(&json!({"days": [{"date": "2026-12-28", "sky": word}, {"date": "2026-12-29", "max": 1}]}))[0].sky
        };
        for (word, _) in SKIES {
            assert!(sky(json!(word)).is_some(), "{word}");
        }
        for (words, means) in [
            ("Clear", Sky::Sun),
            ("mostly_sunny", Sky::Partly),
            ("Partly cloudy", Sky::Partly),
            ("leicht bewölkt", Sky::Partly),
            ("bedeckt", Sky::Cloud),
            ("Light rain", Sky::Drizzle),
            ("Regenschauer", Sky::Rain),
            ("heavy-rain", Sky::Downpour),
            ("Schneeregen", Sky::Sleet),
            ("Schneefall", Sky::Snow),
            ("rain with thunderstorms", Sky::Thunder),
            ("Sturm", Sky::Wind),
            ("Nebel", Sky::Fog),
            ("clear night", Sky::Sun),
        ] {
            assert_eq!(sky(json!(words)), Some(means), "{words}");
        }
        assert_eq!(sky(json!(61)), Some(Sky::Rain));
        assert_eq!(sky(json!("3")), Some(Sky::Cloud));
        assert!(
            why(json!({"days": [{"date": "2026-12-28", "sky": 800}]})).starts_with("days[0].sky")
        );
    }

    /// The lists are those of <https://api.brightsky.dev/openapi.json>.
    #[test]
    fn the_words_of_bright_sky_are_taken_as_they_come() {
        let look = |key: &str, word: &str| {
            let data =
                json!({"hours": [{"time": "12:00", key: word}, {"time": "13:00", "temp": 1}]});
            assert_eq!(check_data("weather", &data), Ok(()), "{word}");
            assert_eq!(ignored("weather", &data), None);
            let of = cover(&data);
            (points(&data)[0].sky, of.scene, of.title.unwrap())
        };
        let own = |sky, scene, title: &str| (Some(sky), Some(scene), title.to_string());
        for (icon, means) in [
            ("clear-day", own(Sky::Sun, Scene::Sun, "Sunny")),
            ("clear-night", own(Sky::Night, Scene::Night, "Clear")),
            (
                "partly-cloudy-day",
                own(Sky::Partly, Scene::Partly, "Partly cloudy"),
            ),
            (
                "partly-cloudy-night",
                own(Sky::PartlyNight, Scene::CloudNight, "Partly clear"),
            ),
            ("cloudy", own(Sky::Cloud, Scene::Cloud, "Cloudy")),
            ("fog", own(Sky::Fog, Scene::Fog, "Fog")),
            ("wind", own(Sky::Wind, Scene::Gale, "Windy")),
            ("rain", own(Sky::Rain, Scene::Rain, "Rain")),
            ("sleet", own(Sky::Sleet, Scene::Snow, "Sleet")),
            ("snow", own(Sky::Snow, Scene::Snow, "Snow")),
            ("hail", own(Sky::Sleet, Scene::Snow, "Sleet")),
            (
                "thunderstorm",
                own(Sky::Thunder, Scene::Storm, "Thunderstorm"),
            ),
            // Only a condition. It says nothing about the clouds.
            ("dry", (None, None, "Dry".to_string())),
        ] {
            assert_eq!(look("sky", icon), means, "{icon}");
            assert_eq!(look("icon", icon), means, "{icon}");
            assert_eq!(look("condition", icon), means, "{icon}");
        }
        let both = json!({"now": {"temp": 1, "sky": "dry", "icon": "cloudy"}});
        assert_eq!(cover(&both).scene, Some(Scene::Cloud));
    }

    /// An hour and the present as the tool prints them.
    #[test]
    fn the_numbers_of_bright_sky_are_known_by_its_names() {
        let own = json!({"now": {"time": "2026-12-28T15:00", "temp": 8.7, "feels": 5.4, "humidity": 77,
                "sky": "partly", "wind": 23, "gust": 36.4},
            "hours": [{"time": "17:00", "temp": 7.6, "rain": 0.1, "chance": 44, "wind": 18, "gust": 39, "sky": "rain"}]});
        let its = json!({"now": {"timestamp": "2026-12-28T15:00:00+01:00", "temperature": 8.7, "feels_like": 5.4,
                "relative_humidity": 77.0, "icon": "partly-cloudy-day", "wind_speed_kmh": 23.0, "wind_gust_kmh": 36.4},
            "hours": [{"timestamp": "2026-12-28T17:00:00+01:00", "temperature": 7.6, "precipitation": 0.1,
                "precipitation_probability": 44.0, "wind_speed": 18.0, "wind_gust_speed": 39.0, "condition": "rain"}]});
        assert_eq!(check_data("weather", &its), Ok(()));
        assert_eq!(ignored("weather", &its), None);
        assert_eq!(card(&its), card(&own));
    }

    #[test]
    fn what_there_is_not_is_no_sky_and_no_warning() {
        let title = |word: &str| {
            let data = json!({"now": {"temp": 1, "sky": word}});
            assert_eq!(check_data("weather", &data), Ok(()), "{word}");
            let of = cover(&data);
            (of.title.unwrap(), of.scene)
        };
        assert_eq!(title("Kein Regen"), ("Dry".to_string(), None));
        assert_eq!(title("windstill"), ("Dry".to_string(), None));
        assert_eq!(
            title("cloudy, no rain"),
            ("Cloudy".to_string(), Some(Scene::Cloud))
        );
        for word in ["NaN", "inf", "61.5"] {
            assert!(
                why(json!({"now": {"sky": word}})).starts_with("now.sky"),
                "{word}"
            );
        }
        for none in [
            json!("none"),
            json!("Keine"),
            json!("no"),
            json!(false),
            json!({"title": "none"}),
            json!({"title": "Keine aktuellen Warnungen", "text": "Keine Warnungen.", "level": "grün"}),
            json!({"title": "No warnings", "level": 0}),
            json!(["Keine Warnungen."]),
            json!("Keine aktuellen amtlichen Unwetterwarnungen"),
            json!("No current weather warnings"),
            json!("no active alerts"),
            json!([]),
        ] {
            let data = json!({"now": {"temp": 1}, "warning": none});
            assert_eq!(check_data("weather", &data), Ok(()), "{none}");
            assert_eq!(card(&data).children.len(), 1, "{none}");
        }
        for one in [
            json!("Kein Winterdienst"),
            json!("Keine Entwarnung: Sturmflut"),
            json!("No swimming: rip current warning"),
            json!("Keine Fahrten wegen Unwetterwarnung"),
            json!({"title": "none", "text": "Sturmflut"}),
            json!({"title": "No alerts missed: storm"}),
            json!({"title": "Notfall"}),
            json!({"text": "Sturm"}),
        ] {
            let data = json!({"now": {"temp": 1}, "warning": one});
            assert_eq!(card(&data).children.len(), 2, "{one}");
        }
    }

    #[test]
    fn a_link_says_where_it_goes() {
        let label = |source: &str, url: &str| {
            let card = card(&json!({"now": {"temp": 1}, "source": source, "url": url}));
            match card.control("page") {
                Some(Node::Button { label, .. }) => label.clone(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(label("dwd.de", "https://evil.example/"), "evil.example");
        assert_eq!(label("dwd.de", "https://www.dwd.de/a"), "www.dwd.de");
        assert_eq!(label("DWD", "https://www.dwd.de/a"), "DWD · www.dwd.de");
        assert_eq!(label("", "https://www.dwd.de/a"), "Open page · www.dwd.de");
    }

    #[test]
    fn a_number_is_rounded_the_same_way_everywhere() {
        let data = json!({"days": [{"date": "2026-12-28", "max": 2.5, "rain": 0.04},
            {"date": "2026-12-29", "max": -2.5, "rain": 0.04}]});
        let all = points(&data);
        assert_eq!(
            (cover(&data).figure.as_deref(), all[0].high),
            (Some("3°"), Some(3))
        );
        let second = all[1].cover.as_ref().unwrap();
        assert_eq!(
            (second.figure.as_deref(), all[1].high),
            (Some("−3°"), Some(-3))
        );
        // Too little to be a number is no bar.
        assert!(all.iter().all(|point| point.amount.is_none()));
    }

    #[test]
    fn a_day_is_one_that_there_is() {
        let german = json!({"lang": "de", "now": {"time": "28.12.2026 14:20"},
            "days": [{"date": "28.12.2026", "max": 1}, {"date": "2026-12-29", "max": 2}]});
        assert_eq!(check_data("weather", &german), Ok(()));
        assert_eq!(points(&german)[0].label, "Heute");
        // Of now only the time is known: the head has it, and is about today.
        assert_eq!(
            cover(&german).over_note.as_deref(),
            Some("Montag, 28. Dezember, 14:20 Uhr")
        );
        for day in ["2026-02-30", "31.02.2026", "12/28/2026", "28.12.26"] {
            let data = json!({"days": [{"date": day, "max": 1}]});
            assert_eq!(
                why(data),
                "days[0].date: must be a day that there is, like 2026-12-28",
                "{day}"
            );
        }
    }

    #[test]
    fn a_fact_without_room_is_named() {
        let facts: Vec<Value> = (0..5)
            .map(|i| json!({"label": format!("F{i}"), "value": i}))
            .collect();
        let data = json!({"now": {"temp": 1, "wind": 3, "humidity": 70}, "facts": facts, "uv": 1});
        assert_eq!(cover(&data).figures.len(), FIGURES);
        assert_eq!(
            ignored("weather", &data).as_deref(),
            Some("uv, facts[4] (F4)")
        );
        // What the card says already is neither shown again nor missed.
        let again = json!({"lang": "de", "days": [{"date": "2026-12-29", "rain": 6.1, "gust": 42.6, "wind": 20.4}],
            "facts": [{"label": "Niederschlag", "value": 6.1, "unit": "mm"},
                {"label": "Böen max.", "value": "42.6", "unit": "km/h"}, {"label": "UV", "value": 1}]});
        let labels: Vec<String> = cover(&again)
            .figures
            .into_iter()
            .map(|of| of.label)
            .collect();
        assert_eq!(labels, ["Regen", "Wind und Böen", "UV"]);
        assert_eq!(ignored("weather", &again), None);
        // Another meaning, another day or another number is news.
        let own = [
            figure("Luftfeuchte", "80".into(), "%"),
            figure("Wind und Böen", "12 / 24".into(), "km/h"),
            figure("Regen", "0".into(), "mm"),
        ];
        for (label, value, unit, same) in [
            ("Bewölkung", "80", "%", false),
            ("Böen morgen", "24", "km/h", false),
            ("Tiefstwert nachts", "1", "°C", false),
            ("Regen", "0.3", "mm", false),
            ("Wind", "24", "km/h", false),
            ("Böen", "24", "m/s", false),
            ("Böen max.", "24.2", "km/h", true),
            ("Luftfeuchtigkeit", "80", "%", true),
            ("Niederschlag", "0", "mm", true),
        ] {
            assert_eq!(
                super::super::repeats(&own, label, value, unit),
                same,
                "{label}"
            );
        }
        let many: Vec<Value> = (0..8)
            .map(|i| json!({"label": format!("F{i}"), "value": i}))
            .collect();
        let recipe = json!({"title": "T", "facts": many});
        assert_eq!(
            ignored("recipe", &recipe).as_deref(),
            Some("facts[6] (F6), facts[7] (F7)")
        );
    }

    #[test]
    fn the_same_hour_of_tomorrow_is_not_now() {
        let first = |time: &str| {
            points(&json!({"now": {"time": "2026-12-28T16:05", "temp": 8}, "hours": [{"time": time, "temp": 7}, {"time": "23:00", "temp": 6}]}))
                .remove(0)
                .label
        };
        assert_eq!(first("16:00"), "Now");
        assert_eq!(first("2026-12-28T16:00"), "Now");
        assert_eq!(first("2026-12-29T16:00"), "16");
    }

    #[test]
    fn the_chance_of_rain_is_a_figure() {
        let data = json!({"lang": "de", "now": {"time": "2026-12-28T14:20", "temp": 3, "chance": 40},
            "days": [{"date": "2026-12-28", "max": 4, "chance": 60}, {"date": "2026-12-29", "max": 4, "chance": "70 %"}],
            "hours": [{"time": "16:00", "temp": 3, "chance": 0}]});
        let risk = |cover: &Cover| {
            let found = cover.figures.iter().find(|of| of.label == "Regenrisiko");
            found.map(|of| format!("{} {}", of.value, of.unit.as_deref().unwrap()))
        };
        assert_eq!(risk(&cover(&data)).as_deref(), Some("40 %"));
        let all: Vec<_> = points(&data)
            .iter()
            .map(|point| point.cover.as_ref().and_then(risk))
            .collect();
        assert_eq!(
            all,
            [None, Some("70 %".to_string()), Some("0 %".to_string())]
        );
        // Also for a host without covers.
        let Node::Course { children, .. } = &card(&data).children[1] else {
            panic!("no course");
        };
        assert!(
            serde_json::to_string(children)
                .unwrap()
                .contains("Regenrisiko 70 %")
        );
    }

    /// Forecasts of the days often say nothing about this minute.
    #[test]
    fn a_time_alone_marks_today_and_the_cover_is_about_that_day() {
        let data = |time: &str| {
            json!({"now": {"time": time}, "days": [{"date": "2026-12-27", "max": 3},
            {"date": "2026-12-28", "max": 4}, {"date": "2026-12-29", "max": 5}]})
        };
        let figure = |time: &str| cover(&data(time)).figure;
        assert_eq!(figure("2026-12-28T14:20").as_deref(), Some("4°"));
        assert_eq!(points(&data("2026-12-28T14:20"))[1].label, "Today");
        assert!(points(&data("2026-12-28T14:20"))[1].cover.is_none());
        assert_eq!(figure("2026-12-01T14:20").as_deref(), Some("3°"));
        let mut sky = data("2026-12-28T14:20");
        sky["now"]["sky"] = json!("rain");
        assert_eq!(cover(&sky).figure.as_deref(), Some("4°"));
    }

    #[test]
    fn one_day_alone_is_all_in_the_cover() {
        let tomorrow = json!({"now": {"time": "2026-12-28T14:20"},
            "days": [{"date": "2026-12-29", "min": 5, "max": 8, "wind": 20, "chance": 45, "sky": "rain"}]});
        assert_eq!(card(&tomorrow).children.len(), 1);
        let said = cover(&tomorrow);
        assert_eq!(said.over_note.as_deref(), Some("Tuesday, 29 December"));
        let labels: Vec<&str> = said.figures.iter().map(|of| of.label.as_str()).collect();
        assert_eq!(labels, ["Chance of rain", "Wind"]);
        assert_eq!(said.note.as_deref(), Some("Low 5°"));
        // Its hours are in view then.
        let mut hourly = tomorrow.clone();
        hourly["hours"] = json!([{"time": "08:00", "temp": 5}, {"time": "09:00", "temp": 6}]);
        assert_eq!(cover(&hourly), said);
        let shown = card(&hourly).children.remove(1);
        assert!(matches!(shown, Node::Course { points, .. } if points.len() == 2));
        // Next to what is now it is news.
        let both = json!({"now": {"temp": 3}, "days": [{"date": "2026-12-28", "max": 8}]});
        assert_eq!(points(&both).len(), 1);
    }

    /// Computer said what it is like now, unasked, and the card was about that.
    #[test]
    fn a_card_about_tomorrow_is_not_about_now() {
        let mut data = json!({"now": {"time": "2026-12-28T16:20", "temp": 7, "sky": "cloud"},
            "days": [{"date": "2026-12-29", "min": 6, "max": 8, "sky": "rain"}],
            "hours": [{"time": "16:00", "temp": 6}, {"time": "17:00", "temp": 7}]});
        let of = cover(&data);
        assert_eq!(
            (of.figure.as_deref(), of.over_note.as_deref()),
            (Some("8°"), Some("Tuesday, 29 December"))
        );
        let labels: Vec<String> = points(&data).into_iter().map(|point| point.label).collect();
        assert_eq!(labels, ["16", "17"], "and none of them is now");

        data["days"] = json!([]);
        data["hours"][0]["time"] = json!("2026-12-29T16:00");
        assert_eq!(cover(&data).figure.as_deref(), Some("6°"));

        // Of today both count, and its hours are in view.
        data["days"] = json!([{"date": "2026-12-28", "max": 9}]);
        assert_eq!(cover(&data).figure.as_deref(), Some("7°"));
        assert!(matches!(
            card(&data).children[2],
            Node::Disclosure { open: true, .. }
        ));
    }

    #[test]
    fn daylight_is_estimated_from_the_date() {
        let light = |date: &str, time: &str| {
            Sun::default().light(Clock::of(time).unwrap(), words::date(date)) == Light::Day
        };
        // Always the darker one near the edge: the sun sets at 16:25 there.
        for (date, dark, first, last, night) in [
            ("2026-12-28", "08:30", "09:00", "15:30", "16:00"),
            ("2027-06-21", "05:30", "06:00", "21:00", "21:30"),
            ("2027-03-20", "06:30", "07:30", "17:45", "18:30"),
            // Summer time from one day to the next.
            ("2027-03-27", "06:20", "07:00", "18:00", "18:30"),
            ("2027-03-28", "07:20", "08:00", "19:00", "19:30"),
            ("2026-10-24", "08:15", "09:00", "17:30", "18:00"),
            ("2026-10-25", "07:15", "08:00", "16:30", "17:00"),
            // Any month.
            ("", "05:00", "06:00", "21:00", "22:00"),
        ] {
            let all = [dark, first, last, night].map(|time| light(date, time));
            assert_eq!(all, [false, true, true, false], "{date}");
        }
    }

    #[test]
    fn in_the_evening_there_is_no_blue_sky() {
        let scene = |now: Value| {
            let data = json!({"now": now});
            assert_eq!(check_data("weather", &data), Ok(()), "{data}");
            cover(&data).scene
        };
        let at = |time: &str, sky: &str| scene(json!({"time": time, "temp": 7, "sky": sky}));
        assert_eq!(at("2026-12-28T18:00", "partly"), Some(Scene::CloudNight));
        assert_eq!(at("2026-12-28T12:00", "partly"), Some(Scene::Partly));
        assert_eq!(at("2027-06-28T18:00", "partly"), Some(Scene::Partly));
        for (time, means) in [
            ("5:00", Scene::Night),
            ("8:00", Scene::Sun),
            ("12:00", Scene::Sun),
            ("17:00", Scene::Sun),
            ("20:00", Scene::Sun),
            ("22:00", Scene::Night),
        ] {
            assert_eq!(at(time, "sun"), Some(means), "{time}");
        }
        assert_eq!(at("20:00", "clear-night"), Some(Scene::Night));
        // The word wins over any time.
        assert_eq!(
            at("2026-12-28T18:00", "partly-cloudy-day"),
            Some(Scene::Partly)
        );
        assert_eq!(
            at("2026-12-28T12:00", "partly-cloudy-night"),
            Some(Scene::CloudNight)
        );
        assert_eq!(at("2026-12-28T12:00", "klare Nacht"), Some(Scene::Night));
        // A given time wins over the estimate, also one alone.
        let sun = |time: &str, key: &str, sun: &str| {
            let mut now = json!({"time": time, "temp": 7, "sky": "sun"});
            now[key] = json!(sun);
            scene(now)
        };
        assert_eq!(sun("2026-12-28T18:00", "sunset", "19:30"), Some(Scene::Sun));
        assert_eq!(
            sun("2026-12-28T18:00", "sunset", "18:10"),
            Some(Scene::Dusk)
        );
        assert_eq!(
            sun("2026-12-28T18:00", "sunrise", "8:37"),
            Some(Scene::Night)
        );
        // And over the word, but only close to it.
        let icon = |time: &str, icon: &str| {
            scene(json!({"time": time, "temp": 7, "icon": icon, "sunset": "16:24"}))
        };
        assert_eq!(icon("2026-12-28T16:20", "clear-day"), Some(Scene::Dusk));
        assert_eq!(
            icon("2026-12-28T16:40", "partly-cloudy-night"),
            Some(Scene::Dusk)
        );
        assert_eq!(icon("2026-12-28T17:00", "clear-day"), Some(Scene::Sun));
        assert_eq!(icon("2026-12-28T15:00", "clear-night"), Some(Scene::Night));
        assert_eq!(
            at("2026-12-28T16:20", "clear-day"),
            Some(Scene::Sun),
            "an estimate"
        );
        // Also that of the day.
        let data = json!({"now": {"time": "2026-12-28T18:00", "temp": 7, "sky": "sun"},
            "days": [{"date": "2026-12-28", "max": 8, "sunset": "19:30"}, {"date": "2026-12-29", "max": 8}]});
        assert_eq!(cover(&data).scene, Some(Scene::Sun));
    }

    #[test]
    fn the_first_hour_says_what_the_head_says() {
        let data = |now: Value| {
            let mut data = json!({"now": now, "hours": [
                {"time": "18:00", "temp": 6.4, "sky": "rain", "text": "Light rain", "rain": 0.3, "gust": 37},
                {"time": "19:00", "temp": 6, "sky": "partly"}]});
            data["now"]["time"] = json!("2026-12-28T18:00");
            data
        };
        let first = |now: Value| points(&data(now)).remove(0);
        let of = first(json!({"temp": 7.6, "sky": "partly", "text": "Dry, mostly cloudy"}));
        assert_eq!((of.sky, of.high), (Some(Sky::PartlyNight), Some(8)));
        assert_eq!(
            (of.amount.is_some(), of.extra.as_deref()),
            (true, Some("37"))
        );
        // Its words are for hosts without this element: the head has them.
        let words = |now: Value| {
            let Some(Node::Course { children, .. }) = card(&data(now)).children.pop() else {
                panic!("no course");
            };
            let Some(Node::Item {
                title, subtitle, ..
            }) = children[0].children().first()
            else {
                panic!("{children:?}");
            };
            assert_eq!(title, "Now");
            subtitle.clone().unwrap()
        };
        let dry = words(json!({"temp": 7.6, "sky": "partly", "text": "Dry, mostly cloudy"}));
        assert!(
            dry.starts_with("Dry, mostly cloudy · Rain 0.3 mm/h"),
            "{dry}"
        );
        let second = points(&data(json!({"temp": 7.6, "sky": "partly"}))).remove(1);
        assert_eq!((second.sky, second.high), (Some(Sky::PartlyNight), Some(6)));

        assert!(words(json!({"temp": 7.6, "sky": "partly"})).starts_with("Partly clear"));
        assert_eq!(
            first(json!({"temp": 7.6, "sky": "dry"})).sky,
            None,
            "not rain"
        );
        // What now does not have is that of the hour.
        let of = first(json!({"temp": 7.6}));
        assert_eq!((of.sky, of.high), (Some(Sky::Rain), Some(8)));
        assert!(words(json!({"temp": 7.6})).starts_with("Light rain"));
        assert_eq!(
            cover(&data(json!({"temp": 7.6}))).scene,
            Some(Scene::RainNight)
        );
        // Dry is no picture, and the clouds of the hour do not contradict it.
        let fog = |now: Value, sky: &str| {
            let mut data = data(now);
            data["hours"][0]["sky"] = json!(sky);
            data["hours"][0]["text"] = json!("High fog");
            let Some(Node::Course {
                points, children, ..
            }) = card(&data).children.pop()
            else {
                panic!("no course");
            };
            let Some(Node::Item { subtitle, .. }) = children[0].children().first() else {
                panic!("{children:?}");
            };
            let head = cover(&data);
            let words = subtitle.clone().unwrap();
            (points[0].sky, words, head.scene, head.title.unwrap())
        };
        let (sky, words, scene, title) =
            fog(json!({"temp": 7, "sky": "dry", "text": "Dry, calm"}), "fog");
        assert_eq!((sky, scene), (Some(Sky::Fog), Some(Scene::FogNight)));
        assert!(words.starts_with("High fog · "), "{words}");
        assert_eq!(title, "Dry, calm");
        let (sky, words, scene, _) = fog(json!({"temp": 7, "sky": "dry"}), "rain");
        assert_eq!((sky, scene), (None, None));
        assert!(words.starts_with("Dry · "), "{words}");
        let without = data(json!({"sky": "partly", "gust": 80}));
        assert_eq!(points(&without)[0].high, Some(6));
        assert_eq!(cover(&without).title.as_deref(), Some("Partly clear"));
        assert_eq!(cover(&without).note.as_deref(), Some("Now: Gusts 80 km/h"));
    }

    #[test]
    fn shortly_before_midnight_the_present_counts() {
        let data = |now: &str, first: &str| {
            json!({"lang": "de", "now": {"time": now, "temp": 2, "gust": 80},
            "hours": [{"time": first, "temp": 1}, {"time": "2027-01-01T03:00", "temp": 0}]})
        };
        let head = |now: &str, first: &str| cover(&data(now, first)).figure;
        assert_eq!(
            head("2026-12-31T23:50", "2027-01-01T00:00").as_deref(),
            Some("2°")
        );
        assert_eq!(
            head("2026-12-31T22:00", "2027-01-01T00:00").as_deref(),
            Some("2°")
        );
        assert_eq!(
            head("2026-12-31T21:50", "2027-01-01T00:00").as_deref(),
            Some("1°")
        );
        assert_eq!(
            head("2026-12-31T16:00", "2026-12-31T20:00").as_deref(),
            Some("2°")
        );
        let of = points(&data("2026-12-31T23:50", "2027-01-01T00:00"));
        assert_eq!(of[0].label, "0", "it is not the hour that is now");
        assert_eq!(
            of[0].cover.as_ref().unwrap().over_note.as_deref(),
            Some("Freitag, 0 Uhr")
        );
        // With the day that they are of, and no date of their own.
        let mut both = data("2026-12-31T23:50", "00:00");
        both["days"] = json!([{"date": "2027-01-01", "max": 5}]);
        assert_eq!(cover(&both).figure.as_deref(), Some("2°"));
    }

    #[test]
    fn the_picture_is_that_of_the_weather() {
        let scene = |sky: &str, hour: u8, temp: i32, later: &str| {
            let data = json!({
                "now": {"time": format!("2026-12-28T{hour:02}:00"), "sky": sky, "temp": temp},
                "days": [{"date": "2026-12-28", "sky": sky, "max": temp}, {"date": "2026-12-30", "sky": later, "max": 3}],
            });
            assert_eq!(check_data("weather", &data), Ok(()));
            cover(&data).scene
        };
        for (sky, by_day, by_night) in [
            ("sun", Scene::Sun, Some(Scene::Night)),
            ("partly", Scene::Partly, Some(Scene::CloudNight)),
            ("cloud", Scene::Cloud, Some(Scene::CloudNight)),
            ("wind", Scene::Gale, Some(Scene::CloudNight)),
            ("fog", Scene::Fog, Some(Scene::FogNight)),
            ("drizzle", Scene::Drizzle, Some(Scene::RainNight)),
            ("rain", Scene::Rain, Some(Scene::RainNight)),
            ("downpour", Scene::Gale, Some(Scene::RainNight)),
            ("sleet", Scene::Snow, Some(Scene::SnowNight)),
            ("snow", Scene::Snow, Some(Scene::SnowNight)),
            ("thunder", Scene::Storm, Some(Scene::Storm)),
        ] {
            assert_eq!(scene(sky, 12, 5, "rain"), Some(by_day), "{sky}");
            assert_eq!(scene(sky, 23, 5, "rain"), by_night, "{sky} at night");
        }
        // What the present says is not taken from the hour beside it.
        let cloudy = json!({
            "now": {"time": "2026-12-28T23:00", "sky": "cloud", "temp": 5},
            "hours": [{"time": "2026-12-28T23:00", "sky": "clear", "temp": 5}, {"time": "2026-12-29T00:00", "sky": "clear", "temp": 5}],
        });
        assert_eq!(cover(&cloudy).scene, Some(Scene::CloudNight));
        // Frost alone is no snow, and snow does not stay where it is warm.
        for (sky, temp, later, shows) in [
            ("sun", -3, "cloud", Scene::Sun),
            ("sun", -3, "snow", Scene::SnowSun),
            ("partly", 0, "snow", Scene::SnowSun),
            ("partly", 1, "snow", Scene::Partly),
            ("sun", -3, "sleet", Scene::Sun),
            ("cloud", -3, "snow", Scene::Cloud),
        ] {
            assert_eq!(
                scene(sky, 12, temp, later),
                Some(shows),
                "{sky}, {temp}, {later}"
            );
        }
        assert_eq!(scene("sun", 23, -3, "snow"), Some(Scene::Night));
    }

    #[test]
    fn a_course_says_what_its_points_are() {
        let per = |data: Value| {
            let mut found = Vec::new();
            card(&data).walk(&mut |node| {
                if let Node::Course { per, .. } = node {
                    found.extend(*per);
                }
            });
            found
        };
        let two = json!([{"date": "2026-12-28", "max": 5}, {"date": "2026-12-29", "max": 5}]);
        let hours = json!([{"time": "14:00", "temp": 5}, {"time": "15:00", "temp": 5}]);
        assert_eq!(per(json!({"days": two})), [Per::Day]);
        assert_eq!(per(json!({"hours": hours})), [Per::Hour]);
        assert_eq!(
            per(json!({"days": two, "hours": hours})),
            [Per::Day, Per::Hour]
        );
    }

    #[test]
    fn a_card_about_tomorrow_says_so() {
        let hours = json!([{"time": "08:00", "temp": 5}, {"time": "09:00", "temp": 6}]);
        let label = json!({"lang": "de", "now": {"time": "2026-12-28T16:20", "temp": 9},
            "days": [{"label": "Morgen", "max": 8}], "hours": hours});
        assert_eq!(cover(&label).figure.as_deref(), Some("8°"));
        assert_eq!(cover(&label).over_note.as_deref(), Some("Morgen"));
        let hour = |data: &Value| {
            let all: Vec<Point> = points(data)
                .into_iter()
                .filter(|point| point.label == "9")
                .collect();
            all[0].cover.clone().unwrap().over_note.unwrap()
        };
        assert_eq!(hour(&label), "Morgen, 9 Uhr");
        let mut dated = label.clone();
        dated["days"][0] = json!({"date": "2026-12-29", "max": 8});
        assert_eq!(hour(&dated), "Dienstag, 9 Uhr");
        dated["days"][0]["date"] = json!("2026-12-28");
        assert_eq!(hour(&dated), "Um 9 Uhr");
        let alone = json!({"now": {"time": "2026-12-28T16:20"}, "hours": [
            {"time": "2026-12-29T08:00", "temp": 5}, {"time": "2026-12-29T09:00", "temp": 5}]});
        assert_eq!(cover(&alone).over_note.as_deref(), Some("Tuesday, 8:00"));
    }

    #[test]
    fn what_is_known_of_now_is_said_without_a_temperature() {
        let data = json!({"lang": "de", "now": {"time": "28.12.2026, 14:20", "sky": "rain", "text": "Es schüttet", "gust": 80},
            "days": [{"date": "2026-12-28", "min": 4, "max": 8}, {"date": "2026-12-29", "max": 5}]});
        let of = cover(&data);
        assert_eq!(of.figure.as_deref(), Some("8°"));
        assert_eq!(
            of.note.as_deref(),
            Some("Tiefstwert 4° · Jetzt: Es schüttet, Böen 80 km/h")
        );
        assert_eq!(
            of.over_note.as_deref(),
            Some("Montag, 28. Dezember, 14:20 Uhr")
        );
    }

    #[test]
    fn the_time_is_read_whole_or_not_at_all() {
        let read = |text: &str| Clock::of(text).map(Clock::full);
        for (text, means) in [
            ("08.37 Uhr", "8:37"),
            ("08:37", "8:37"),
            ("8", "8:00"),
            ("8 Uhr", "8:00"),
            ("2:20 pm", "14:20"),
            ("28.12.2026, 14:20", "14:20"),
            ("28.12.2026 um 14.20 Uhr", "14:20"),
            ("2026-12-28T14:20:00.000Z", "14:20"),
            ("2026-12-28T14:20+01:00", "14:20"),
        ] {
            assert_eq!(read(text).as_deref(), Some(means), "{text}");
        }
        for text in ["8-10", "8.5", "28.12.", "25:00", "8.", "8+1"] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn a_warning_is_shown_if_any_part_of_it_is_one() {
        let shown = |warning: Value| {
            let data = json!({"lang": "de", "now": {"temp": 1}, "warning": warning});
            assert_eq!(check_data("weather", &data), Ok(()), "{data}");
            let mut shown = None;
            card(&data).walk(&mut |node| {
                if let Node::Item {
                    title,
                    subtitle,
                    icon: Some(Icon::Warning),
                    ..
                } = node
                {
                    shown = Some((title.clone(), subtitle.clone().unwrap_or_default()));
                }
            });
            shown.unwrap()
        };
        let of = |title: &str, more: &str| (title.to_string(), more.to_string());
        let sea = "Sturmflut an der Nordsee";
        assert_eq!(
            shown(json!({"title": "Keine aktuellen Warnungen", "text": sea})),
            of(sea, "")
        );
        assert_eq!(
            shown(json!({"title": "none", "text": sea, "level": "rot"})),
            of(sea, "rot")
        );
        assert_eq!(
            shown(json!({"title": "none", "level": "rot"})),
            of("Stufe rot", "")
        );
        assert_eq!(
            shown(json!({"title": "Keine Warnungen", "level": 3})),
            of("Stufe 3", "")
        );
        assert_eq!(
            shown(json!({"title": "none", "text": "none", "level": "Stufe 3"})),
            of("Stufe 3", "")
        );
    }

    #[test]
    fn a_day_without_a_date_is_named_as_it_is_written() {
        for key in ["date", "label"] {
            let mut data = json!({"lang": "de", "days": [{"max": 8}], "hours": [
                {"time": "08:00", "temp": 5}, {"time": "09:00", "temp": 6}]});
            data["days"][0][key] = json!("Dienstag");
            assert_eq!(cover(&data).over_note.as_deref(), Some("Dienstag"), "{key}");
            let hours = points(&data);
            let last = hours.last().unwrap().cover.as_ref().unwrap();
            assert_eq!(last.over_note.as_deref(), Some("Dienstag, 9 Uhr"), "{key}");
        }
    }

    #[test]
    fn only_what_the_data_says_is_called_today() {
        let labels = |now: Value| {
            let data = json!({"now": now, "days": [{"date": "2026-12-28", "max": 4}, {"date": "2026-12-29", "max": 5}]});
            let labels: Vec<String> = points(&data).into_iter().map(|point| point.label).collect();
            let node = card(&data).children.remove(1);
            let Node::Course { current, .. } = node else {
                panic!("no course");
            };
            (labels, current)
        };
        let of = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
        assert_eq!(
            labels(json!({"time": "2026-12-28T14:20"})),
            (of("Today", "Tue"), Some(0))
        );
        assert_eq!(
            labels(json!({"time": "2026-12-29 09:00"})),
            (of("Mon", "Today"), Some(1))
        );
        assert_eq!(
            labels(json!({"time": "14:20", "temp": 3})),
            (of("Mon", "Tue"), None)
        );
    }
}
