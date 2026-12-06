//! Dates as the save files store them: ISO 8601, UTC, whole seconds (no fractions), the format
//! the original macOS build wrote. Every date the app creates is truncated to whole seconds, so a
//! comparison gives the same answer before and after a relaunch.

use chrono::{DateTime, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serializer};

pub type Date = DateTime<Utc>;

/// "Distant past": the date used for values that were never set (year 1, as the original build).
pub fn distant_past() -> Date {
    Utc.from_utc_datetime(&NaiveDate::from_ymd_opt(1, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap())
}

/// The current time, at the precision the files are saved with.
pub fn now() -> Date {
    saved_precision(Utc::now())
}

/// A date at the precision it is saved with (whole seconds, rounded down).
pub fn saved_precision(date: Date) -> Date {
    Utc.timestamp_opt(date.timestamp(), 0).single().unwrap_or(date)
}

pub fn format(date: &Date) -> String {
    date.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// ISO 8601 with or without fractional seconds, any offset.
pub fn parse(text: &str) -> Option<Date> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(text).ok().map(|d| d.with_timezone(&Utc))
}

pub mod iso {
    use super::*;

    pub fn serialize<S: Serializer>(date: &Date, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format(date))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Date, D::Error> {
        let text = String::deserialize(d)?;
        parse(&text).ok_or_else(|| serde::de::Error::custom(format!("invalid date: {text}")))
    }
}

pub mod iso_opt {
    use super::*;

    pub fn serialize<S: Serializer>(date: &Option<Date>, s: S) -> Result<S::Ok, S::Error> {
        match date {
            Some(d) => s.serialize_str(&format(d)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Date>, D::Error> {
        let text = Option::<String>::deserialize(d)?;
        match text {
            None => Ok(None),
            Some(t) => parse(&t).map(Some).ok_or_else(|| serde::de::Error::custom(format!("invalid date: {t}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_whole_seconds_and_year_one() {
        let d = parse("2026-11-21T10:15:30Z").unwrap();
        assert_eq!(format(&d), "2026-11-21T10:15:30Z");
        assert_eq!(format(&distant_past()), "0001-01-01T00:00:00Z");
        assert_eq!(parse("0001-01-01T00:00:00Z").unwrap(), distant_past());
        let frac = parse("2026-11-21T10:15:30.789Z").unwrap();
        assert_eq!(saved_precision(frac), d);
    }
}
