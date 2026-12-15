//! Daemon log lines on stderr, each prefixed with its UTC time (RFC 3339, whole seconds).

use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// Writes one log line stamped with the current UTC time; takes `format!` arguments.
#[macro_export]
macro_rules! daemon_log {
    ($($arg:tt)*) => {
        eprintln!("{}", $crate::log::line(::time::OffsetDateTime::now_utc(), &format!($($arg)*)))
    };
}

/// `<RFC 3339 UTC seconds> kyra-sessiond: <message>`.
pub fn line(at: OffsetDateTime, message: &str) -> String {
    let utc = at.to_offset(UtcOffset::UTC);
    let whole = utc.replace_nanosecond(0).unwrap_or(utc);
    let stamp = whole
        .format(&Rfc3339)
        .unwrap_or_else(|_| "0000-00-00T00:00:00Z".into());
    format!("{stamp} kyra-sessiond: {message}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Date, Month};

    #[test]
    fn a_line_starts_with_the_utc_second() {
        let at = Date::from_calendar_date(2026, Month::December, 14)
            .and_then(|day| day.with_hms_milli(17, 45, 14, 987))
            .and_then(|local| Ok(local.assume_offset(UtcOffset::from_hms(-5, 0, 0)?)))
            .expect("a valid time");
        assert_eq!(
            line(at, "accept failed"),
            "2026-12-14T22:45:14Z kyra-sessiond: accept failed"
        );
    }
}
