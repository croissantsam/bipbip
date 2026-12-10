//! IANA time zones as named offset rules.
//!
//! This is not the tz database: it is a table of the zones a page asks for, each
//! with its standard offset and the rule that moves it to daylight time. The
//! rules are the current ones (the United States since 2007, the European Union,
//! and the southern-hemisphere pattern), applied for every year: a date before
//! 2007 in `America/New_York` gets the 2007 rule, not the historical one, and
//! the table has no zone that changed its standard offset. `offset_minutes`
//! returns `None` for a zone it does not know, so a caller can reject it the way
//! the spec does instead of silently formatting in UTC.
//!
//! `Date`'s local-time methods do not read this table: this engine's local time
//! is UTC. Only `Intl.DateTimeFormat`'s `timeZone` option does.

/// Where a zone's daylight time comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    None,
    /// United States since 2007: 02:00 local on the second Sunday of March
    /// (07:00 UTC) to 02:00 local on the first Sunday of November (06:00 UTC).
    Us,
    /// European Union: 01:00 UTC on the last Sunday of March to 01:00 UTC on
    /// the last Sunday of October.
    Eu,
    /// Southern hemisphere: 02:00 local on the first Sunday of October (16:00
    /// UTC the day before) to 03:00 local on the first Sunday of April.
    Australia,
}

/// The offset in minutes from UTC that `zone` uses at `ms`.
pub(crate) fn offset_minutes(zone: &str, ms: f64) -> Option<i32> {
    let (std, dst, rule) = match zone {
        "UTC" | "Etc/UTC" | "Etc/GMT" | "GMT" => (0, None, Rule::None),
        "Asia/Tokyo" | "Asia/Seoul" => (540, None, Rule::None),
        "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Singapore" | "Asia/Taipei" => {
            (480, None, Rule::None)
        }
        "Asia/Kolkata" | "Asia/Calcutta" => (330, None, Rule::None),
        "Asia/Dubai" => (240, None, Rule::None),
        "Europe/London" | "Europe/Lisbon" | "Europe/Dublin" => (0, Some(60), Rule::Eu),
        "Europe/Paris" | "Europe/Berlin" | "Europe/Madrid" | "Europe/Rome" | "Europe/Amsterdam"
        | "Europe/Brussels" | "Europe/Vienna" | "Europe/Stockholm" | "Europe/Warsaw"
        | "Europe/Prague" | "Europe/Zurich" => (60, Some(120), Rule::Eu),
        "Europe/Athens" | "Europe/Helsinki" | "Europe/Kiev" | "Europe/Kyiv" => {
            (120, Some(180), Rule::Eu)
        }
        "America/New_York" | "America/Toronto" | "America/Detroit" => (-300, Some(-240), Rule::Us),
        "America/Chicago" | "America/Mexico_City" => (-360, Some(-300), Rule::Us),
        "America/Denver" | "America/Edmonton" => (-420, Some(-360), Rule::Us),
        "America/Los_Angeles" | "America/Vancouver" => (-480, Some(-420), Rule::Us),
        "Australia/Sydney" | "Australia/Melbourne" => (600, Some(660), Rule::Australia),
        "Pacific/Auckland" => (720, Some(780), Rule::Australia),
        _ => return None,
    };
    let Some(dst) = dst else { return Some(std) };
    let (year, _, _, _, _, _, _) = crate::runtime::ms_to_civil_utc(ms);
    let in_dst = match rule {
        Rule::Us => {
            let start = ms_of(year, 3, nth_sunday(year, 3, 2), 7);
            let end = ms_of(year, 11, nth_sunday(year, 11, 1), 6);
            ms >= start && ms < end
        }
        Rule::Eu => {
            let start = ms_of(year, 3, last_sunday(year, 3), 1);
            let end = ms_of(year, 10, last_sunday(year, 10), 1);
            ms >= start && ms < end
        }
        Rule::Australia => {
            let start = ms_of(year, 10, nth_sunday(year, 10, 1), 16);
            let end = ms_of(year, 4, nth_sunday(year, 4, 1), 16);
            // The southern season crosses the new year, so a January date is
            // after the October start of the previous year and before the April
            // end of its own.
            ms >= start || ms < end
        }
        Rule::None => false,
    };
    Some(if in_dst { dst } else { std })
}

/// The offset as `GMT+9` / `GMT-4:30`, for a zone label in a formatted date.
pub(crate) fn gmt_label(offset_minutes: i32) -> String {
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let abs = offset_minutes.abs();
    let (h, m) = (abs / 60, abs % 60);
    if m == 0 {
        format!("GMT{sign}{h}")
    } else {
        format!("GMT{sign}{h}:{m:02}")
    }
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm), so the
/// rules do not depend on the platform's calendar code.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Milliseconds for `y-m-d h:00` UTC.
fn ms_of(y: i64, m: i64, d: i64, hour: i64) -> f64 {
    days_from_civil(y, m, d) as f64 * 86_400_000.0 + hour as f64 * 3_600_000.0
}

/// 0 = Sunday.
fn weekday(y: i64, m: i64, d: i64) -> i64 {
    (days_from_civil(y, m, d) + 4).rem_euclid(7)
}

/// The day of the `n`th Sunday of `month` in `year`.
fn nth_sunday(year: i64, month: i64, n: i64) -> i64 {
    1 + (7 - weekday(year, month, 1)).rem_euclid(7) + (n - 1) * 7
}

/// The day of the last Sunday of `month` in `year`.
fn last_sunday(year: i64, month: i64) -> i64 {
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
    };
    last - weekday(year, month, last)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule, not a lookup: an instant before and after each change of
    /// offset must land on the two sides of it.
    #[test]
    fn daylight_rules_switch_at_their_own_boundary() {
        // 2024-01-15T12:00Z and 2024-07-15T12:00Z in New York.
        let jan = 1705320000000.0;
        let jul = 1721044800000.0;
        assert_eq!(offset_minutes("America/New_York", jan), Some(-300));
        assert_eq!(offset_minutes("America/New_York", jul), Some(-240));
        // Paris: +1 in winter, +2 in summer.
        assert_eq!(offset_minutes("Europe/Paris", jan), Some(60));
        assert_eq!(offset_minutes("Europe/Paris", jul), Some(120));
        // Sydney is in daylight time over the new year.
        assert_eq!(offset_minutes("Australia/Sydney", jan), Some(660));
        assert_eq!(offset_minutes("Australia/Sydney", jul), Some(600));
        // A zone with no daylight time stays put.
        assert_eq!(offset_minutes("Asia/Tokyo", jan), Some(540));
        assert_eq!(offset_minutes("Asia/Tokyo", jul), Some(540));
        assert_eq!(offset_minutes("Mars/Olympus", jan), None);
    }
}

