//! UTC timestamps and calendar dates in Ranvier's public types.
//!
//! Ranvier used `chrono`, which is unmaintained (RUSTSEC-2026-0543). Since
//! 0.55 the public types use the [`time`] crate (re-exported here, so callers
//! need no extra dependency): [`Timestamp`] is `time::OffsetDateTime` in UTC,
//! [`Date`] is `time::Date`.
//!
//! The wire form is unchanged: timestamps serialize as RFC 3339 in UTC with a
//! `Z` offset and 0, 3, 6 or 9 fractional digits, exactly as chrono's
//! `DateTime<Utc>` did, so stored documents, audit records and the hashes
//! computed over them stay the same. Dates serialize as `YYYY-MM-DD`.

pub use time;

use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// A point in time (UTC). Construct with [`now`] or [`parse_rfc3339`].
pub type Timestamp = OffsetDateTime;
/// A calendar date.
pub type Date = time::Date;
/// A signed span of time (`time::Duration::hours(1)`).
pub type Duration = time::Duration;

/// The current time in UTC.
pub fn now() -> Timestamp {
    OffsetDateTime::now_utc()
}

/// Today's date in UTC.
pub fn today() -> Date {
    now().date()
}

/// RFC 3339 in UTC as chrono wrote it: `Z` offset, fractional seconds with
/// 0, 3, 6 or 9 digits.
pub fn format_rfc3339(value: Timestamp) -> String {
    let value = value.to_offset(UtcOffset::UTC);
    let nanos = value.nanosecond();
    let fraction = if nanos == 0 {
        String::new()
    } else if nanos.is_multiple_of(1_000_000) {
        format!(".{:03}", nanos / 1_000_000)
    } else if nanos.is_multiple_of(1_000) {
        format!(".{:06}", nanos / 1_000)
    } else {
        format!(".{nanos:09}")
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{fraction}Z",
        value.year(),
        u8::from(value.month()),
        value.day(),
        value.hour(),
        value.minute(),
        value.second()
    )
}

/// Parse an RFC 3339 timestamp (any offset), returned in UTC.
pub fn parse_rfc3339(text: &str) -> Result<Timestamp, time::error::Parse> {
    OffsetDateTime::parse(text, &Rfc3339).map(|value| value.to_offset(UtcOffset::UTC))
}

/// Parse a `YYYY-MM-DD` date.
pub fn parse_date(text: &str) -> Option<Date> {
    let format = time::macros::format_description!("[year]-[month]-[day]");
    Date::parse(text, &format).ok()
}

/// Milliseconds since the Unix epoch (negative before 1970).
pub fn unix_millis(value: Timestamp) -> i64 {
    (value.unix_timestamp_nanos() / 1_000_000) as i64
}

/// Serde for [`Timestamp`] in the chrono-compatible RFC 3339 form:
/// `#[serde(with = "ranvier_core::timestamp::rfc3339")]`.
pub mod rfc3339 {
    use super::{Timestamp, format_rfc3339, parse_rfc3339};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format_rfc3339(*value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_rfc3339(&text).map_err(serde::de::Error::custom)
    }

    /// For `Option<Timestamp>`.
    pub mod option {
        use super::{Timestamp, format_rfc3339, parse_rfc3339};
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(
            value: &Option<Timestamp>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match value {
                Some(value) => serializer.serialize_some(&format_rfc3339(*value)),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<Timestamp>, D::Error> {
            Option::<String>::deserialize(deserializer)?
                .map(|text| parse_rfc3339(&text).map_err(serde::de::Error::custom))
                .transpose()
        }
    }
}

/// Serde for [`Date`] as `YYYY-MM-DD`: `#[serde(with = "ranvier_core::timestamp::date")]`.
pub mod date {
    use super::{Date, parse_date};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Date, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Date, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_date(&text).ok_or_else(|| serde::de::Error::custom(format!("invalid date {text:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_matches_chrono_auto_si() {
        // Expected strings are what chrono 0.4's DateTime<Utc> serialized.
        for (nanos, expected) in [
            (0, "2026-01-01T00:00:00Z"),
            (120_000_000, "2026-01-01T00:00:00.120Z"),
            (123_400_000, "2026-01-01T00:00:00.123400Z"),
            (123_456_000, "2026-01-01T00:00:00.123456Z"),
            (123_456_789, "2026-01-01T00:00:00.123456789Z"),
            (1, "2026-01-01T00:00:00.000000001Z"),
        ] {
            let value = parse_rfc3339("2026-01-01T00:00:00Z")
                .unwrap()
                .replace_nanosecond(nanos)
                .unwrap();
            assert_eq!(format_rfc3339(value), expected);
            assert_eq!(parse_rfc3339(expected).unwrap(), value);
        }
        let offset = parse_rfc3339("2026-01-01T09:00:00+09:00").unwrap();
        assert_eq!(format_rfc3339(offset), "2026-01-01T00:00:00Z");
    }

    #[test]
    fn serde_round_trips() {
        #[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
        struct Doc {
            #[serde(with = "rfc3339")]
            at: Timestamp,
            #[serde(with = "rfc3339::option", default)]
            maybe: Option<Timestamp>,
            #[serde(with = "date")]
            day: Date,
        }
        let doc = Doc {
            at: parse_rfc3339("2026-12-14T04:23:40.5Z").unwrap(),
            maybe: None,
            day: parse_date("2026-12-14").unwrap(),
        };
        let text = serde_json::to_string(&doc).unwrap();
        assert_eq!(
            text,
            r#"{"at":"2026-12-14T04:23:40.500Z","maybe":null,"day":"2026-12-14"}"#
        );
        assert_eq!(serde_json::from_str::<Doc>(&text).unwrap(), doc);
        assert!(parse_date("2026-13-01").is_none());
        assert_eq!(
            unix_millis(parse_rfc3339("1970-01-01T00:00:01.5Z").unwrap()),
            1_500
        );
    }
}
