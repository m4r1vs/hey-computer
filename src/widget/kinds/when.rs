//! Times of the data as the person who reads the card has them: in their time
//! zone, whatever zone they are written in.
//!
//! A time is two numbers. [`Moment::civil`] is where it stands on a calendar,
//! and [`Moment::at`] is what an interval is measured with: in the night in
//! which the clocks change, the two do not go alike.
//!
//! No clock and no file is read. The rules of the zones come with the program,
//! so a card is the same on every machine.

use std::cell::Cell;

use jiff::Timestamp;
use jiff::civil;
use jiff::tz::{Offset, TimeZone};
use time::Date;

use super::super::limits::LABEL_CHARS;
use super::super::reading::Row;
use super::words::{Clock, Lang, dated, no_date};

pub(super) const DAY: i64 = 24 * 60;

/// How a time is asked for, in the words of a refusal.
const TIME: &str = "must be a time like 2027-01-12T10:30";
const TIME_OR_DAY: &str =
    "must be a time like 2027-01-12T10:30, or a day like 2027-01-12 if it takes the whole day";
const TWO_TIMES: &str =
    "must be one time: give \"start\" and \"end\" (a zone stands behind seconds, 10:30:00-05:00)";

const NO_SECONDS: &str =
    "must have seconds before a zone behind a minus, like 2027-01-12T10:30:00-05:00";

/// A point in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Moment {
    /// Minutes on the calendar of the card's zone, each day with 24 hours.
    pub civil: i64,
    /// Minutes that have passed. Without a zone the same as `civil`.
    pub at: i64,
}

impl Moment {
    /// The day it is on, as a number: that of [`day_number`].
    pub fn day(self) -> i64 {
        self.civil.div_euclid(DAY)
    }

    pub fn clock(self) -> String {
        clock(self.civil)
    }
}

/// `9:05`, of minutes since any midnight.
pub(super) fn clock(minutes: i64) -> String {
    let minutes = minutes.rem_euclid(DAY);
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

pub(super) fn day_number(date: Date) -> i64 {
    i64::from(date.to_julian_day())
}

pub(super) fn date_of(day: i64) -> Date {
    i32::try_from(day)
        .ok()
        .and_then(|day| Date::from_julian_day(day).ok())
        .unwrap_or(Date::MIN)
}

/// `2 h 15`, `45 min`
pub(super) fn length(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, rest) => format!("{rest} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, rest) => format!("{hours} h {rest}"),
    }
}

/// What a text or an object of the data names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    Day(i64),
    At(Moment),
}

impl When {
    pub fn day(self) -> i64 {
        match self {
            When::Day(day) => day,
            When::At(moment) => moment.day(),
        }
    }

    pub fn moment(self) -> Option<Moment> {
        match self {
            When::Day(_) => None,
            When::At(moment) => Some(moment),
        }
    }
}

/// The time zone of a card.
#[derive(Default)]
pub(super) struct Zone {
    zone: Option<TimeZone>,
    /// If `zone` is only what the clocks say at `now`: that minute.
    seen: Option<i64>,
    /// The offset that the times are written with, if there is no zone.
    written: Cell<Option<Offset>>,
    /// Why the times cannot be told without a zone.
    unclear: Cell<Option<&'static str>>,
}

impl Zone {
    pub fn of(top: &Row<'_>) -> Self {
        Zone {
            zone: named(top, "zone"),
            ..Zone::default()
        }
    }

    /// That of `now`, where the data names none: `2027-01-12T09:40+01:00`.
    pub fn or_that_of(self, now: &str) -> Self {
        let offset = dated(now).and_then(|(_, rest)| offset(rest));
        let Some(offset) = offset.filter(|of| self.zone.is_none() && *of != Offset::UTC) else {
            return self;
        };
        let mut zone = Zone {
            zone: Some(TimeZone::fixed(offset)),
            ..self
        };
        zone.seen = zone
            .parse(now, None, None)
            .and_then(When::moment)
            .map(|now| now.at);
        zone
    }

    pub fn is_known(&self) -> bool {
        self.zone.is_some()
    }

    /// Without a zone the times are shown as they are written. That is right
    /// for `10:30+01:00` and wrong for `09:30Z`, and as soon as they are
    /// written in more than one zone.
    pub fn check(&self, top: &Row<'_>) {
        if let Some(why) = self.unclear.get() {
            top.problem(
                "zone",
                format!("needs the time zone of the person, like Europe/Berlin, because {why}"),
            );
        }
    }

    /// The first minute of `day`.
    pub fn midnight(&self, day: i64) -> i64 {
        self.moment(date_of(day), Clock { hour: 0, minute: 0 }, None, None)
            .at
    }

    /// What the clocks of the card say at the minute `at`.
    pub fn here(&self, at: i64) -> Moment {
        let civil = self.zone.as_ref().and_then(|zone| {
            let time = Timestamp::from_second(at.checked_mul(60)?).ok()?;
            minutes_of(zone.to_datetime(time))
        });
        Moment {
            civil: civil.unwrap_or(at),
            at,
        }
    }

    /// `own` is the zone of a time that names no offset.
    fn moment(
        &self,
        date: Date,
        clock: Clock,
        offset: Option<Offset>,
        own: Option<&TimeZone>,
    ) -> Moment {
        let civil = day_number(date) * DAY + i64::from(clock.minutes());
        let as_written = Moment { civil, at: civil };
        let Some(zone) = &self.zone else {
            let other = offset.is_some() && self.written.get().is_some_and(|of| Some(of) != offset);
            if offset == Some(Offset::UTC) {
                self.unclear.set(Some("there are times in UTC"));
            } else if other || own.is_some() {
                self.unclear
                    .set(Some("there are times in the zones of other places"));
            }
            self.written.set(offset.or(self.written.get()));
            return as_written;
        };
        let written = civil::date(
            date.year() as i16,
            u8::from(date.month()) as i8,
            date.day() as i8,
        )
        .at(clock.hour as i8, clock.minute as i8, 0, 0);
        let at = match offset {
            Some(offset) => offset.to_timestamp(written),
            None => own.unwrap_or(zone).to_timestamp(written),
        };
        let Ok(at) = at else {
            return as_written;
        };
        let minute = at.as_second().div_euclid(60);
        if let Some(seen) = self.seen
            && offset.is_some_and(|offset| offset != zone.to_offset(at))
            && have_changed(seen, minute)
        {
            self.unclear
                .set(Some("the clocks change between `now` and other times"));
        }
        self.here(minute)
    }

    /// The time or day under the first of `names`, also as Google has it, in an
    /// object. A time of day alone is on `day`, if there is one.
    ///
    /// The end of an entry can be a time of day alone, too. It is written as
    /// the start is.
    pub fn read(
        &self,
        row: &Row<'_>,
        names: &[&'static str],
        own: Option<&TimeZone>,
        day: Option<i64>,
    ) -> Option<When> {
        let (name, value) = row.first(names)?;
        if value.is_object() {
            let row = row.object(name, "");
            let own = named(&row, "timeZone");
            return self
                .text(&row, "dateTime", own.as_ref(), None)
                .or_else(|| self.text(&row, "date", None, None));
        }
        self.text(row, name, own, day)
    }

    /// The same of an entry that takes whole days: the day that is written,
    /// `2027-01-12T00:00:00Z` too, unless it is midnight here that is meant.
    pub fn read_day(&self, row: &Row<'_>, name: &'static str) -> Option<When> {
        let is_midnight = |when: &When| {
            when.moment()
                .is_none_or(|time| time.civil.rem_euclid(DAY) == 0)
        };
        let written = Zone::default().read(row, &[name], None, None)?;
        if is_midnight(&written) {
            return Some(written);
        }
        self.read(row, &[name], None, None)
            .filter(is_midnight)
            .or(Some(written))
    }

    fn text(
        &self,
        row: &Row<'_>,
        name: &'static str,
        own: Option<&TimeZone>,
        day: Option<i64>,
    ) -> Option<When> {
        row.obj.get(name)?;
        let text = row.line(&[name], LABEL_CHARS);
        let read = self.parse(&text, own, day);
        if read.is_none() {
            let reason = match day {
                _ if is_two_times(&text) => match name {
                    "start" | "end" | "dateTime" => TWO_TIMES,
                    _ => NO_SECONDS,
                },
                _ if no_date(&text) => "must be a day that there is, like 2027-01-12",
                Some(_) => TIME,
                None => TIME_OR_DAY,
            };
            row.problem(name, reason);
        }
        read
    }

    fn parse(&self, text: &str, own: Option<&TimeZone>, day: Option<i64>) -> Option<When> {
        let (date, rest) = match dated(text) {
            Some((date, "")) => return Some(When::Day(day_number(date))),
            Some((date, rest)) => (date, rest),
            None => (date_of(day?), text),
        };
        // The end of a day, as some write it.
        if let Some("" | ":00") = rest.strip_prefix("24:00") {
            let clock = Clock { hour: 0, minute: 0 };
            let next = date_of(day_number(date) + 1);
            return Some(When::At(self.moment(next, clock, None, own)));
        }
        if is_two_times(rest) {
            return None;
        }
        let clock = Clock::of(rest)?;
        Some(When::At(self.moment(date, clock, offset(rest), own)))
    }
}

/// The day and the offset that the time under `name` is written with, also as
/// Google has it.
pub(super) fn written(row: &Row<'_>, name: &'static str) -> (Option<i64>, Option<Offset>) {
    let text = match row.obj.obj(name) {
        time if time.is_some() => time.text("dateTime"),
        _ => row.obj.text(name),
    };
    let dated = dated(&text);
    let rest = dated.map_or(text.as_str(), |(_, rest)| rest);
    (dated.map(|(date, _)| day_number(date)), offset(rest))
}

fn minutes_of(time: civil::DateTime) -> Option<i64> {
    let month = time::Month::try_from(u8::try_from(time.month()).ok()?).ok()?;
    let day = u8::try_from(time.day()).ok()?;
    let date = Date::from_calendar_date(i32::from(time.year()), month, day).ok()?;
    Some(day_number(date) * DAY + i64::from(time.hour()) * 60 + i64::from(time.minute()))
}

/// Whether clocks were changed between two minutes, in one of the places that
/// stand for all that do it. An offset does not say which place it is from.
fn have_changed(one: i64, other: i64) -> bool {
    ["Europe/Berlin", "America/New_York", "Australia/Sydney"]
        .into_iter()
        .filter_map(|name| TimeZone::get(name).ok())
        .any(|zone| {
            let offset = |at: i64| {
                let time = Timestamp::from_second(at.checked_mul(60)?).ok()?;
                Some(zone.to_offset(time))
            };
            offset(one) != offset(other)
        })
}

/// `10:30-11:30`. Behind a time without seconds it could be a zone as well,
/// and the card would show another time.
fn is_two_times(text: &str) -> bool {
    let time = dated(text).map_or(text, |(_, time)| time);
    time.split_once(['-', '–', '—']).is_some_and(|(from, to)| {
        from.trim().starts_with(|ch: char| ch.is_ascii_digit())
            && to.trim().starts_with(|ch: char| ch.is_ascii_digit())
            && from.matches(':').count() == 1
    })
}

/// The zone under `name`, like `Europe/Berlin` or `+01:00`.
pub(super) fn named(row: &Row<'_>, name: &'static str) -> Option<TimeZone> {
    let text = row.line(&[name], LABEL_CHARS);
    if text.is_empty() {
        return None;
    }
    let zone = match text.starts_with(['+', '-']) {
        true => offset(&text).map(TimeZone::fixed),
        false => TimeZone::get(&text).ok(),
    };
    if zone.is_none() {
        row.problem(name, "must be the name of a time zone, like Europe/Berlin");
    }
    zone
}

/// What a time says it is ahead of UTC: `10:30Z`, `10:30:00+01:00`, `+0100`.
fn offset(time: &str) -> Option<Offset> {
    let time = time.trim();
    if time.ends_with(['Z', 'z']) {
        return Some(Offset::UTC);
    }
    let sign = time.rfind(['+', '-'])?;
    let digits: String = time[sign + 1..].chars().filter(|ch| *ch != ':').collect();
    if !matches!(digits.len(), 2 | 4) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = |text: &str| text.parse::<i32>().unwrap_or(0);
    let seconds = number(&digits[..2]) * 3600 + number(&digits[2..]) * 60;
    let ahead = if time[sign..].starts_with('-') { -1 } else { 1 };
    Offset::from_seconds(ahead * seconds).ok()
}

/// `15:00 in Vancouver`: what `moment` is where `own` is the zone, if the
/// clocks there say something else than on the card.
pub(super) fn elsewhere(moment: Moment, own: &TimeZone, lang: Lang) -> Option<String> {
    let there = own.to_datetime(Timestamp::from_second(moment.at.checked_mul(60)?).ok()?);
    let minutes = i64::from(there.hour()) * 60 + i64::from(there.minute());
    if minutes == moment.civil.rem_euclid(DAY) {
        return None;
    }
    // `America/Argentina/Buenos_Aires`
    let place = own.iana_name()?.rsplit('/').next()?.replace('_', " ");
    let here = date_of(moment.day());
    let day = match i64::from(there.day()) == i64::from(here.day()) {
        true => String::new(),
        false => {
            let next = there.date()
                > civil::date(
                    here.year() as i16,
                    u8::from(here.month()) as i8,
                    here.day() as i8,
                );
            let day = date_of(moment.day() + if next { 1 } else { -1 });
            format!("{} ", lang.weekday(day))
        }
    };
    Some(format!("{day}{} in {place}", clock(minutes)))
}

/// When the data was read.
#[derive(Debug, Clone, Copy)]
pub(super) struct Now {
    pub day: i64,
    /// Not if only the day is given.
    pub time: Option<Moment>,
}

impl Now {
    /// A time of day alone is no `now`: on the day of the card it would make
    /// what is still to come look as if it were over.
    pub fn of(top: &Row<'_>, zone: &Zone) -> Option<Self> {
        let text = top.obj.text("now");
        if dated(&text).is_none() && Clock::of(&text).is_some() {
            top.problem("now", "needs its day too, like 2027-01-12T09:40");
            return None;
        }
        let when = zone.read(top, &["now"], None, None)?;
        Some(Now {
            day: when.day(),
            time: when.moment(),
        })
    }

    /// `9:40` on `day`, and with the day in front of it on another one.
    pub fn told(self, day: i64, lang: Lang) -> Option<String> {
        let clock = self.time.map(Moment::clock);
        let away = (self.day - day).abs();
        match (away, clock) {
            (0, clock) => clock,
            (1..=6, Some(clock)) => Some(format!("{} {clock}", lang.short_day(date_of(self.day)))),
            _ => Some(self.date(day, lang)),
        }
    }

    /// `9 January`, seen from `day`.
    pub fn date(self, day: i64, lang: Lang) -> String {
        let of = date_of(self.day);
        in_year(of, Some(date_of(day).year()), lang)
    }
}

/// `12 January`, and `12 January 2028` if that is not the year of `now`, or if
/// nobody knows which one is.
pub(super) fn date_told(day: i64, now: Option<Now>, lang: Lang) -> String {
    in_year(date_of(day), now.map(|now| date_of(now.day).year()), lang)
}

fn in_year(date: Date, year: Option<i32>, lang: Lang) -> String {
    let told = lang.day_and_month(date);
    match year == Some(date.year()) {
        true => told,
        false => format!("{told} {}", date.year()),
    }
}

/// `9:05`, and `Tue 23:15` on another day than `day`.
pub(super) fn clock_on(time: Moment, day: i64, lang: Lang) -> String {
    match time.day() == day {
        true => time.clock(),
        false => format!("{} {}", lang.short_day(date_of(time.day())), time.clock()),
    }
}
