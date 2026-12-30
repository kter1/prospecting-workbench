//! Keep persisted timestamps compatible with existing UTC SQLite values.
use time::format_description::well_known::{Rfc2822, Rfc3339};
use time::macros::format_description;
use time::{Date, OffsetDateTime};

pub fn parse(raw: &str) -> Result<OffsetDateTime, time::error::Parse> {
    OffsetDateTime::parse(raw, &Rfc3339)
}

pub fn http(raw: &str) -> Result<OffsetDateTime, time::error::Parse> {
    OffsetDateTime::parse(raw, &Rfc2822)
}

pub fn stamp(value: OffsetDateTime) -> String {
    value
        .to_offset(time::UtcOffset::UTC)
        .format(&Rfc3339)
        .expect("representable UTC timestamp")
        .replace('Z', "+00:00")
}

pub fn filename() -> String {
    OffsetDateTime::now_utc()
        .format(format_description!(
            "[year][month][day]-[hour][minute][second]"
        ))
        .expect("valid UTC timestamp")
}

pub fn iso(raw: &str) -> Result<Date, time::error::Parse> {
    Date::parse(raw, format_description!("[year]-[month]-[day]"))
}

pub fn reopening(raw: &str) -> Option<Date> {
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    iso(&normalized)
        .or_else(|_| {
            Date::parse(
                &normalized,
                format_description!(
                    "[month repr:long case_sensitive:false] [day padding:none] [year]"
                ),
            )
        })
        .or_else(|_| {
            Date::parse(
                &normalized,
                format_description!(
                    "[month repr:short case_sensitive:false] [day padding:none] [year]"
                ),
            )
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_timestamps_dates_and_retry_headers_still_work() {
        let old = "2026-06-01T03:00:00.123456+00:00";
        assert_eq!(stamp(parse(old).unwrap()), old);
        assert_eq!(
            stamp(parse("2026-05-31T23:00:00.123456-04:00").unwrap()),
            old
        );
        assert_eq!(
            http("Mon, 01 Jun 2026 03:00:00 GMT").unwrap(),
            parse("2026-06-01T03:00:00Z").unwrap()
        );
        let date = iso("2026-06-01").unwrap();
        assert_eq!(serde_json::to_string(&date).unwrap(), r#""2026-06-01""#);
        assert_eq!(
            serde_json::from_str::<Date>(r#""2026-06-01""#).unwrap(),
            date
        );
        assert_eq!(reopening("JUN  1 2026"), Some(date));
        assert_eq!(reopening("June 01 2026"), Some(date));
        assert!(reopening("2025-02-29").is_none());
    }
}
