//! PHP/Laravel-style `date()` formatting - not a general date-parsing or
//! date-arithmetic library, just enough to format an already-known
//! `time::UtcDateTime` using PHP's own format-character vocabulary
//! (`Y`, `m`, `d`, `F`, `j`, `S`, ...), so a converted Blade `date('Y-m-d')`
//! call reads the same as the Laravel source it came from.
//!
//! Exists specifically as the target of `larust-convert`'s Blade
//! expression translator (`larust_convert::blade::expr::translate`'s
//! `"date"` function-call arm) - that translator only ever emits a call
//! here after checking every character in the format string against the
//! **same** recognized set [`format`] below implements (kept in sync by
//! hand, documented on both sides, since the two live in separate crates
//! with no shared table to enforce it structurally).
//!
//! [`strtotime`] is deliberately **not** a port of PHP's real
//! `strtotime()` - that function accepts an enormous range of natural-
//! language and relative date expressions ("next monday", "+3 days"),
//! genuinely fuzzy parsing this framework's conversion tooling won't
//! silently guess at. What's here only recognizes the common *machine-
//! readable* timestamp shapes an Eloquent `created_at`/`updated_at`
//! column actually serializes as - the one real, observed use this exists
//! for (`strtotime($model['updated_at'])`) - and falls back to the
//! current instant rather than failing when the string doesn't match one
//! of them, a deliberate best-effort choice for this specific helper
//! (unlike the *converter's* own convert-time refusals, which are about
//! what's safe to auto-*generate*, not what's safe to *run*).
//!
//! Built on `time`, not `chrono` - `chrono` is unmaintained with no fixed
//! upgrade path (RUSTSEC-2026-0543, see `.cargo/audit.toml`). `UtcDateTime`
//! is the precise analog of chrono's `DateTime<Utc>`: statically
//! guaranteed UTC (no runtime offset field to get wrong), unlike the more
//! general `OffsetDateTime`. `time` has no strftime-style `%Y`-specifier
//! formatting at all, so every PHP code below reads a typed component
//! directly (`.year()`, `.month()`, ...) and formats it by hand - the same
//! "deterministic, mechanical computation" approach this file's own `S`
//! (ordinal suffix) already used even under chrono, now applied uniformly.

use time::macros::format_description;
use time::{Date, PlainDateTime, UtcDateTime};

/// The current instant - `larust_support::date::now()`, Laravel's own
/// `now()` helper (`rust-laravel.md`'s "helpers worth preserving" list).
pub fn now() -> UtcDateTime {
    UtcDateTime::now()
}

/// See this module's own doc comment for exactly what this does and
/// doesn't cover. Tried in order: RFC 3339 (`2026-08-17T12:00:00Z`),
/// MySQL/Eloquent's own `created_at`/`updated_at` format
/// (`2026-08-17 12:00:00`), then a bare date (`2026-08-17`) - falls back
/// to [`now`] if none match.
pub fn strtotime(s: &str) -> UtcDateTime {
    if let Ok(dt) = UtcDateTime::parse(s, &time::format_description::well_known::Rfc3339) {
        return dt;
    }
    if let Ok(naive) = PlainDateTime::parse(
        s,
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
    ) {
        return naive.as_utc();
    }
    if let Ok(date) = Date::parse(s, format_description!("[year]-[month]-[day]")) {
        if let Ok(naive) = date.with_hms(0, 0, 0) {
            return naive.as_utc();
        }
    }
    now()
}

/// Formats `when` using a PHP `date()`-style format string: each
/// character is either one of the recognized format codes below or a
/// literal passed through unchanged (PHP's own punctuation/whitespace
/// convention - `date('Y-m-d')`'s `-` characters are literal, not format
/// codes). Deliberately **not** a complete port of PHP's `date()` - only
/// the common codes real Blade templates use; anything else is simply
/// emitted literally, which is safe *here* only because
/// `larust-convert`'s own converter-time check already rejects any format
/// string containing a character outside this exact set before it ever
/// generates a call to this function - nothing reaches this function at
/// runtime that wasn't already vetted at convert time.
pub fn format(when: UtcDateTime, php_format: &str) -> String {
    let mut out = String::with_capacity(php_format.len());
    for ch in php_format.chars() {
        match ch {
            'Y' => out.push_str(&when.year().to_string()),
            'y' => out.push_str(&format!("{:02}", when.year().rem_euclid(100))),
            'm' => out.push_str(&format!("{:02}", when.month() as u8)),
            'n' => out.push_str(&(when.month() as u8).to_string()),
            'd' => out.push_str(&format!("{:02}", when.day())),
            'j' => out.push_str(&when.day().to_string()),
            'F' => out.push_str(&when.month().to_string()),
            'M' => out.push_str(&when.month().to_string()[..3]),
            'l' => out.push_str(&when.weekday().to_string()),
            'D' => out.push_str(&when.weekday().to_string()[..3]),
            'H' => out.push_str(&format!("{:02}", when.hour())),
            'G' => out.push_str(&when.hour().to_string()),
            'h' => out.push_str(&format!("{:02}", hour_12(when.hour()))),
            'g' => out.push_str(&hour_12(when.hour()).to_string()),
            'i' => out.push_str(&format!("{:02}", when.minute())),
            's' => out.push_str(&format!("{:02}", when.second())),
            'A' => out.push_str(if when.hour() < 12 { "AM" } else { "PM" }),
            'a' => out.push_str(if when.hour() < 12 { "am" } else { "pm" }),
            // ISO-8601 day of week: Monday = 1 ... Sunday = 7.
            'N' => out.push_str(&when.weekday().number_from_monday().to_string()),
            // Sunday = 0 ... Saturday = 6.
            'w' => out.push_str(&when.weekday().number_days_from_sunday().to_string()),
            // The English ordinal suffix (`1st`, `2nd`, `3rd`, `4th`, ...,
            // `11th`, `12th`, `13th`, `21st`, ...) - PHP's own `date('S')`.
            // A deterministic, mechanical computation from the day-of-
            // month, not a guess - `time` has no built-in equivalent
            // either.
            'S' => out.push_str(ordinal_suffix(when.day())),
            other => out.push(other),
        }
    }
    out
}

/// PHP's 12-hour format never shows `0` - midnight and noon are both
/// `12`. `when.hour()` is always `0..=23`.
fn hour_12(hour_24: u8) -> u8 {
    match hour_24 % 12 {
        0 => 12,
        other => other,
    }
}

/// `11`/`12`/`13` (and `111`/`112`/`113`, ...) are `"th"` even though they
/// end in `1`/`2`/`3` - the standard English ordinal-suffix exception,
/// checked via `% 100` before the normal `% 10` rule.
fn ordinal_suffix(day: u8) -> &'static str {
    match day % 100 {
        11..=13 => "th",
        _ => match day % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Month, Time};

    fn sample(year: i32, month: u8, day: u8) -> UtcDateTime {
        Date::from_calendar_date(year, Month::try_from(month).unwrap(), day)
            .unwrap()
            .with_time(Time::from_hms(14, 5, 9).unwrap())
            .as_utc()
    }

    #[test]
    fn formats_year_month_day_with_a_literal_separator() {
        assert_eq!(format(sample(2026, 8, 17), "Y-m-d"), "2026-08-17");
    }

    #[test]
    fn formats_full_month_name_and_ordinal_day() {
        assert_eq!(format(sample(2026, 8, 1), "F jS, Y"), "August 1st, 2026");
        assert_eq!(format(sample(2026, 8, 2), "F jS, Y"), "August 2nd, 2026");
        assert_eq!(format(sample(2026, 8, 3), "F jS, Y"), "August 3rd, 2026");
        assert_eq!(format(sample(2026, 8, 4), "F jS, Y"), "August 4th, 2026");
        assert_eq!(format(sample(2026, 8, 11), "F jS, Y"), "August 11th, 2026");
        assert_eq!(format(sample(2026, 8, 21), "F jS, Y"), "August 21st, 2026");
    }

    #[test]
    fn formats_time_components() {
        assert_eq!(format(sample(2026, 8, 17), "H:i:s"), "14:05:09");
    }

    #[test]
    fn passes_through_characters_outside_the_recognized_set_literally() {
        // Safe here only because the converter-time whitelist already
        // rejected anything reaching this function with such a character -
        // this just documents the fallback, not a claim of full coverage.
        assert_eq!(format(sample(2026, 8, 17), "Q"), "Q");
    }

    #[test]
    fn strtotime_parses_rfc3339() {
        let parsed = strtotime("2026-08-17T14:05:09Z");
        assert_eq!(format(parsed, "Y-m-d H:i:s"), "2026-08-17 14:05:09");
    }

    #[test]
    fn strtotime_parses_the_eloquent_timestamp_format() {
        let parsed = strtotime("2026-08-17 14:05:09");
        assert_eq!(format(parsed, "Y-m-d H:i:s"), "2026-08-17 14:05:09");
    }

    #[test]
    fn strtotime_parses_a_bare_date() {
        let parsed = strtotime("2026-08-17");
        assert_eq!(format(parsed, "Y-m-d H:i:s"), "2026-08-17 00:00:00");
    }

    #[test]
    fn strtotime_falls_back_to_now_for_an_unrecognized_string() {
        let before = now();
        let parsed = strtotime("next monday");
        assert!(parsed >= before);
    }
}
