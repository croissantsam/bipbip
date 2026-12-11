/// Parse a date string and return milliseconds since epoch.
// Simplified implementation - handles common ISO 8601 formats and RFC 2822
pub fn parse_date_string(s: &str) -> f64 {
    let s = s.trim();
    if s.is_empty() {
        return f64::NAN;
    }

    // Try parsing as a number first (timestamp)
    if let Ok(n) = s.parse::<f64>() {
        return n;
    }

    // Try ISO 8601 format: YYYY-MM-DDTHH:mm:ss.sssZ or similar
    // This is a simplified parser for common cases
    if let Some(ms) = parse_iso8601(s) {
        return ms;
    }

    // Try RFC 2822 / common format: "Mon, 25 Dec 2023 12:34:56 GMT"
    if let Some(ms) = parse_rfc2822(s) {
        return ms;
    }

    f64::NAN
}

/// Parse ISO 8601 date string (simplified)
pub(crate) fn parse_iso8601(s: &str) -> Option<f64> {
    // Format: YYYY-MM-DDTHH:mm:ss.sssZ or YYYY-MM-DD or YYYY-MM
    let s = s.trim();

    // Split date and time parts
    let (date_part, time_part) = if let Some(idx) = s.find('T') {
        (&s[..idx], &s[idx + 1..])
    } else {
        (s, "")
    };

    // Parse date: YYYY-MM-DD
    let date_parts: Vec<&str> = date_part.split('-').collect();
    if date_parts.len() < 3 {
        return None;
    }

    let year = date_parts[0].parse::<i64>().ok()?;
    let month = date_parts[1].parse::<i64>().ok()?; // 1-12
    let day = date_parts[2].parse::<i64>().ok()?; // 1-31

    // Default time values
    let mut hours = 0;
    let mut minutes = 0;
    let mut seconds = 0;
    let mut milliseconds = 0;
    let mut is_utc = false;

    if !time_part.is_empty() {
        // Check for Z suffix
        let time_part = if time_part.ends_with('Z') {
            is_utc = true;
            &time_part[..time_part.len() - 1]
        } else {
            time_part
        };

        // Parse time: HH:mm:ss.sss
        let time_parts: Vec<&str> = time_part.split(':').collect();
        if time_parts.len() >= 2 {
            hours = time_parts[0].parse::<i64>().ok()?;
            minutes = time_parts[1].parse::<i64>().ok()?;

            if time_parts.len() >= 3 {
                let sec_parts: Vec<&str> = time_parts[2].split('.').collect();
                seconds = sec_parts[0].parse::<i64>().ok()?;
                if sec_parts.len() >= 2 {
                    // Parse milliseconds (pad/truncate to 3 digits)
                    let ms_str = sec_parts[1];
                    let ms_val = if ms_str.len() >= 3 {
                        &ms_str[..3]
                    } else {
                        ms_str
                    };
                    milliseconds = ms_val.parse::<i64>().ok()?;
                    // Adjust for precision
                    if ms_str.len() == 1 {
                        milliseconds *= 100;
                    } else if ms_str.len() == 2 {
                        milliseconds *= 10;
                    } else if ms_str.len() > 3 {
                        // Already handled by truncation
                    }
                }
            }
        }

        // Handle timezone offset like +HH:mm or -HH:mm
        if !is_utc {
            // Simplified: ignore timezone offset for now, treat as local
        }
    }

    // Convert to UTC milliseconds
    let ms = if is_utc {
        utc_date_to_ms(
            year as f64,
            (month - 1) as f64,
            day as f64,
            hours as f64,
            minutes as f64,
            seconds as f64,
            milliseconds as f64,
        )
    } else {
        // For local time, we'll treat as UTC for simplicity (no timezone support)
        local_date_to_ms(
            year as f64,
            (month - 1) as f64,
            day as f64,
            hours as f64,
            minutes as f64,
            seconds as f64,
            milliseconds as f64,
        )
    };

    Some(ms)
}

/// Parse RFC 2822 date string (simplified)
pub(crate) fn parse_rfc2822(s: &str) -> Option<f64> {
    // Format: "Mon, 25 Dec 2023 12:34:56 GMT"
    // This is a very simplified parser
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }

    // Skip day of week (parts[0])
    let day = parts[1].trim_end_matches(',').parse::<i64>().ok()?;
    let month_str = parts[2];
    let year = parts[3].parse::<i64>().ok()?;
    let time_parts: Vec<&str> = parts[4].split(':').collect();
    if time_parts.len() < 3 {
        return None;
    }
    let hours = time_parts[0].parse::<i64>().ok()?;
    let minutes = time_parts[1].parse::<i64>().ok()?;
    let seconds = time_parts[2].parse::<i64>().ok()?;

    let month = months.iter().position(|&m| m == month_str)? as i64;

    // Assume UTC for RFC 2822
    Some(utc_date_to_ms(
        year as f64,
        month as f64,
        day as f64,
        hours as f64,
        minutes as f64,
        seconds as f64,
        0.0,
    ))
}

/// Convert UTC date components to milliseconds since epoch
pub fn utc_date_to_ms(
    year: f64,
    month: f64,
    day: f64,
    hours: f64,
    minutes: f64,
    seconds: f64,
    ms: f64,
) -> f64 {
    // Use a simple day-count algorithm (days since 1970-01-01)
    let y = year as i64;
    let m = month as i64; // 0-11
    let d = day as i64; // 1-31

    // Adjust for month/year overflow
    let (y, m) = if m < 0 || m > 11 {
        let years = m.div_euclid(12);
        let months = m.rem_euclid(12);
        (y + years, months)
    } else {
        (y, m)
    };

    // Days since epoch (1970-01-01)
    let days = days_from_civil(y, m + 1, d) - days_from_civil(1970, 1, 1);

    let total_ms =
        days as f64 * 86400000.0 + hours * 3600000.0 + minutes * 60000.0 + seconds * 1000.0 + ms;

    total_ms
}

/// Convert local date components to milliseconds since epoch
// For simplicity, we treat local time as UTC (no timezone support)
pub fn local_date_to_ms(
    year: f64,
    month: f64,
    day: f64,
    hours: f64,
    minutes: f64,
    seconds: f64,
    ms: f64,
) -> f64 {
    utc_date_to_ms(year, month, day, hours, minutes, seconds, ms)
}

/// Days since civil 1970-01-01 (from Howard Hinnant's algorithm)
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // Returns number of days since civil 1970-01-01. Negative for dates before.
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

/// Convert milliseconds since epoch to civil date (UTC)
pub(crate) fn ms_to_civil_utc(ms: f64) -> (i64, i64, i64, i64, i64, i64, i64) {
    // Returns (year, month[1-12], day, hours, minutes, seconds, milliseconds)
    let days = (ms / 86400000.0).floor() as i64;
    let ms_of_day = (ms - days as f64 * 86400000.0) as i64;

    let (y, m, d) = civil_from_days(days + days_from_civil(1970, 1, 1));

    let hours = ms_of_day / 3600000;
    let minutes = (ms_of_day % 3600000) / 60000;
    let seconds = (ms_of_day % 60000) / 1000;
    let milliseconds = ms_of_day % 1000;

    (y, m, d, hours, minutes, seconds, milliseconds)
}

/// Convert days since epoch to civil date
pub(crate) fn civil_from_days(mut z: i64) -> (i64, i64, i64) {
    // Howard Hinnant's algorithm
    z += 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = mp + if mp < 10 { 3 } else { -9 }; // [1, 12]
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

/// Convert ms to ISO 8601 string (UTC)
pub fn ms_to_iso_string(ms: f64) -> String {
    let (y, m, d, h, min, s, ms_part) = ms_to_civil_utc(ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y, m, d, h, min, s, ms_part
    )
}

/// Convert ms to UTC string (simplified)
pub fn ms_to_utc_string(ms: f64) -> String {
    let (y, m, d, h, min, s, _) = ms_to_civil_utc(ms);
    pub(crate) const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    pub(crate) const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let day_of_week = (days_from_civil(y, m, d) + 4) % 7; // 1970-01-01 was Thursday
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[day_of_week as usize],
        d,
        MONTHS[(m - 1) as usize],
        y,
        h,
        min,
        s
    )
}

/// Convert ms to local date string (simplified - same as UTC)
pub fn date_to_string(ms: f64) -> String {
    if ms.is_finite() {
        ms_to_utc_string(ms)
    } else {
        "Invalid Date".to_string()
    }
}

// UTC getters
pub fn ms_to_utc_year(ms: f64) -> f64 {
    ms_to_civil_utc(ms).0 as f64
}
pub fn ms_to_utc_month(ms: f64) -> f64 {
    (ms_to_civil_utc(ms).1 - 1) as f64
} // 0-11
pub fn ms_to_utc_date(ms: f64) -> f64 {
    ms_to_civil_utc(ms).2 as f64
}
pub fn ms_to_utc_day(ms: f64) -> f64 {
    (days_from_civil(
        ms_to_civil_utc(ms).0,
        ms_to_civil_utc(ms).1,
        ms_to_civil_utc(ms).2,
    ) + 4)
        .rem_euclid(7) as f64
}
pub fn ms_to_utc_hours(ms: f64) -> f64 {
    ms_to_civil_utc(ms).3 as f64
}
pub fn ms_to_utc_minutes(ms: f64) -> f64 {
    ms_to_civil_utc(ms).4 as f64
}
pub fn ms_to_utc_seconds(ms: f64) -> f64 {
    ms_to_civil_utc(ms).5 as f64
}
pub fn ms_to_utc_milliseconds(ms: f64) -> f64 {
    ms_to_civil_utc(ms).6 as f64
}

// Local getters (same as UTC for now - no timezone support)
pub fn ms_to_local_year(ms: f64) -> f64 {
    ms_to_utc_year(ms)
}
pub fn ms_to_local_month(ms: f64) -> f64 {
    ms_to_utc_month(ms)
}
pub fn ms_to_local_date(ms: f64) -> f64 {
    ms_to_utc_date(ms)
}
pub fn ms_to_local_day(ms: f64) -> f64 {
    ms_to_utc_day(ms)
}
pub fn ms_to_local_hours(ms: f64) -> f64 {
    ms_to_utc_hours(ms)
}
pub fn ms_to_local_minutes(ms: f64) -> f64 {
    ms_to_utc_minutes(ms)
}
pub fn ms_to_local_seconds(ms: f64) -> f64 {
    ms_to_utc_seconds(ms)
}
pub fn ms_to_local_milliseconds(ms: f64) -> f64 {
    ms_to_utc_milliseconds(ms)
}
