//! Date and time formatting for `Intl.DateTimeFormat`.

/// The language tables a formatter renders with.
#[derive(Clone, Copy, PartialEq)]
pub enum Lang {
    En,
    Fr,
    Ja,
}

/// A resolved `DateTimeFormat`: which components were asked for, in which
/// style, and which language's tables render them.
#[derive(Clone)]
pub struct DateSpec {
    pub locale: String,
    pub lang: Lang,
    /// The zone the civil fields are computed in (`UTC` unless asked for).
    pub time_zone: String,
    pub weekday: Option<String>,
    pub year: Option<String>,
    pub month: Option<String>,
    pub day: Option<String>,
    pub hour: Option<String>,
    pub minute: Option<String>,
    pub second: Option<String>,
    pub hour12: bool,
    /// `dateStyle`/`timeStyle` as requested, only so `resolvedOptions` can
    /// report them: the components above are what renders.
    pub date_style: Option<String>,
    pub time_style: Option<String>,
}

fn literal(text: &str) -> (String, String) {
    ("literal".to_string(), text.to_string())
}

/// The formatted pieces, in order. `format` concatenates them and
/// `formatToParts` reports them, so the two cannot disagree. `None` is a
/// non-finite time value, which the caller reports as a `RangeError`.
pub fn format_parts(ms: f64, spec: &DateSpec) -> Option<Vec<(String, String)>> {
    if !ms.is_finite() {
        return None;
    }
    // Every field below is the zone's civil time: shift the instant by the
    // zone's offset and read the UTC calendar of the result.
    let offset = crate::timezone::offset_minutes(&spec.time_zone, ms).unwrap_or(0);
    let zoned = ms + offset as f64 * 60_000.0;
    let (year, month, day, hour, minute, second, _) = crate::dates::ms_to_civil_utc(zoned);
    // A requested weekday promotes a numeric month to its long name, which is
    // what browsers print for `{ weekday, year, month, day }`.
    let month_style = spec.month.as_ref().map(|m| {
        if spec.weekday.is_some() && matches!(m.as_str(), "numeric" | "2-digit") {
            "long".to_string()
        } else {
            m.clone()
        }
    });
    let numeric_month = !matches!(
        month_style.as_deref(),
        Some("long") | Some("short") | Some("narrow")
    );
    let month_text = |style: &str| {
        if numeric_month {
            number_field(month, style)
        } else {
            month_name(month, style, spec.lang)
        }
    };

    let mut date: Vec<(String, String)> = Vec::new();
    match spec.lang {
        // ja-JP: 2024年1月15日, then the weekday with no separator.
        Lang::Ja => {
            if let Some(style) = &spec.year {
                date.push(("year".to_string(), format!("{}年", year_field(year, style))));
            }
            if let Some(style) = &month_style {
                date.push((
                    "month".to_string(),
                    format!("{}月", number_field(month, style)),
                ));
            }
            if let Some(style) = &spec.day {
                date.push(("day".to_string(), format!("{}日", number_field(day, style))));
            }
            if let Some(style) = &spec.weekday {
                date.push(("weekday".to_string(), weekday_name(zoned, style, Lang::Ja)));
            }
        }
        // en-US: month, day, year.
        Lang::En => {
            if let Some(style) = &month_style {
                date.push(("month".to_string(), month_text(style)));
            }
            if let Some(style) = &spec.day {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(" "));
                }
                date.push(("day".to_string(), number_field(day, style)));
            }
            if let Some(style) = &spec.year {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(", "));
                }
                date.push(("year".to_string(), year_field(year, style)));
            }
        }
        // fr-FR: day, month, year.
        Lang::Fr => {
            if let Some(style) = &spec.day {
                date.push(("day".to_string(), number_field(day, style)));
            }
            if let Some(style) = &month_style {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(" "));
                }
                date.push(("month".to_string(), month_text(style)));
            }
            if let Some(style) = &spec.year {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(" "));
                }
                date.push(("year".to_string(), year_field(year, style)));
            }
        }
    }
    if numeric_month && spec.lang != Lang::Ja {
        let mut joined: Vec<(String, String)> = Vec::new();
        for (i, part) in date.into_iter().enumerate() {
            if i > 0 {
                joined.push(literal("/"));
            }
            joined.push(part);
        }
        date = joined;
    }
    if let (Some(style), true) = (&spec.weekday, spec.lang != Lang::Ja) {
        let name = weekday_name(zoned, style, spec.lang);
        if date.is_empty() {
            date.push(("weekday".to_string(), name));
        } else {
            date.insert(0, literal(if spec.lang == Lang::En { ", " } else { " " }));
            date.insert(0, ("weekday".to_string(), name));
        }
    }

    let mut time: Vec<(String, String)> = Vec::new();
    if let Some(style) = &spec.hour {
        time.push(("hour".to_string(), hour_field(hour, style, spec.hour12)));
    }
    for (style, kind, value) in [
        (&spec.minute, "minute", minute),
        (&spec.second, "second", second),
    ] {
        if let Some(style) = style {
            if !time.is_empty() {
                time.push(literal(":"));
            }
            time.push((kind.to_string(), number_field(value, style)));
        }
    }
    if spec.hour12 && spec.hour.is_some() {
        time.push(literal(if hour < 12 { " AM" } else { " PM" }));
    }
    let zone_name = matches!(spec.time_style.as_deref(), Some("full") | Some("long"));
    if zone_name && !time.is_empty() {
        // The zone's long and short names coincide: the IANA identifier's offset
        // label, which is what a reader needs and what the table can prove.
        let label = if matches!(spec.time_zone.as_str(), "UTC" | "Etc/UTC" | "GMT") {
            "UTC".to_string()
        } else {
            crate::timezone::gmt_label(offset)
        };
        time.push(literal(&format!(" {label}")));
    }
    if !date.is_empty() && !time.is_empty() {
        date.push(literal(if spec.lang == Lang::En { ", " } else { " " }));
    }
    date.extend(time);
    Some(date)
}

/// A numeric field: `2-digit` zero-pads, `numeric` does not.
fn number_field(n: i64, style: &str) -> String {
    if style == "2-digit" {
        format!("{:02}", n)
    } else {
        n.to_string()
    }
}

fn year_field(year: i64, style: &str) -> String {
    if style == "2-digit" {
        format!("{:02}", year.rem_euclid(100))
    } else {
        year.to_string()
    }
}

/// `hour12` folds 13..23 into 1..11, with 12 at noon and midnight.
fn hour_field(hour: i64, style: &str, hour12: bool) -> String {
    if hour12 {
        number_field(if hour % 12 == 0 { 12 } else { hour % 12 }, style)
    } else {
        number_field(hour, style)
    }
}

fn month_name(month: i64, style: &str, lang: Lang) -> String {
    const EN_LONG: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const EN_SHORT: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const FR_LONG: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];
    const FR_SHORT: [&str; 12] = [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ];
    let i = (month.clamp(1, 12) - 1) as usize;
    if lang == Lang::Ja {
        // A Japanese month name is the number and 月; the long, short and narrow
        // forms differ only in whether the number is padded.
        return match style {
            "2-digit" => format!("{:02}月", month.clamp(1, 12)),
            _ => format!("{}月", month.clamp(1, 12)),
        };
    }
    let (long, short) = match lang {
        Lang::En => (EN_LONG[i], EN_SHORT[i]),
        Lang::Fr => (FR_LONG[i], FR_SHORT[i]),
        Lang::Ja => unreachable!("handled above"),
    };
    match style {
        "long" => long.to_string(),
        "short" => short.to_string(),
        // `narrow`: the first letter of the long name.
        _ => long.chars().next().unwrap_or_default().to_string(),
    }
}

fn weekday_name(ms: f64, style: &str, lang: Lang) -> String {
    const EN_LONG: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const EN_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const FR_LONG: [&str; 7] = [
        "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
    ];
    const FR_SHORT: [&str; 7] = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];
    const JA_LONG: [&str; 7] = [
        "日曜日",
        "月曜日",
        "火曜日",
        "水曜日",
        "木曜日",
        "金曜日",
        "土曜日",
    ];
    let i = crate::dates::ms_to_utc_day(ms).rem_euclid(7.0) as usize;
    let (long, short) = match lang {
        Lang::En => (EN_LONG[i], EN_SHORT[i]),
        Lang::Fr => (FR_LONG[i], FR_SHORT[i]),
        Lang::Ja => (JA_LONG[i], JA_LONG[i]),
    };
    match style {
        "long" => long.to_string(),
        "short" => short.to_string(),
        _ => long.chars().next().unwrap_or_default().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(lang: Lang, hour12: bool) -> DateSpec {
        DateSpec {
            locale: "en".to_string(),
            lang,
            time_zone: "UTC".to_string(),
            weekday: None,
            year: Some("numeric".to_string()),
            month: Some("numeric".to_string()),
            day: Some("numeric".to_string()),
            hour: None,
            minute: None,
            second: None,
            hour12,
            date_style: None,
            time_style: None,
        }
    }

    /// Why: a non-finite time is the one input the formatter refuses, and the
    /// caller turns that `None` into the `RangeError` JS expects.
    #[test]
    fn a_non_finite_time_has_no_parts() {
        assert!(format_parts(f64::NAN, &spec(Lang::En, true)).is_none());
        assert!(format_parts(0.0, &spec(Lang::En, true)).is_some());
    }

    /// Why: the numeric month/day/year order differs by language, and that is
    /// the table the formatter reads.
    #[test]
    fn the_language_sets_the_numeric_field_order() {
        // 2024-01-15T00:00Z.
        let ms = 1705276800000.0;
        let parts = |lang| {
            format_parts(ms, &spec(lang, true))
                .unwrap()
                .into_iter()
                .map(|(_, text)| text)
                .collect::<String>()
        };
        assert_eq!(parts(Lang::En), "1/15/2024");
        assert_eq!(parts(Lang::Fr), "15/1/2024");
        assert_eq!(parts(Lang::Ja), "2024年1月15日");
    }
}
