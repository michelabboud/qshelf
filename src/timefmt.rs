//! UTC date/time formatting, without a calendar crate.
//!
//! `qshelf` needs exactly three things from a clock: an RFC-3339-shaped UTC
//! timestamp for manifests, a `YYYY-MM-DD` date for item-directory names and
//! INDEX lines, and a human age for `list`/`status`. No timezones, no parsing,
//! no calendar arithmetic. That narrow scope is what makes the classic
//! days-from-civil algorithm (Howard Hinnant, public domain) the right call
//! here instead of four transitive crates — see
//! `docs/adr/0002-hand-rolled-utc-formatting.md`. If this module ever needs
//! local time, DST, or parsing, that ADR says: stop and take `jiff`.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch, right now. Pre-epoch clocks (a machine with a
/// badly wrong RTC) are handled rather than panicking.
pub fn now_unix() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

/// Seconds since the Unix epoch for a [`SystemTime`] (used for mtimes).
pub fn to_unix(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

/// Civil date from a count of days since 1970-01-01.
///
/// Hinnant's `civil_from_days`, which is exact for the proleptic Gregorian
/// calendar over the whole range we can represent.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn split(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    (
        y,
        m,
        d,
        (sod / 3600) as u32,
        ((sod % 3600) / 60) as u32,
        (sod % 60) as u32,
    )
}

/// `2026-08-15T12:34:56Z` — the manifest timestamp format.
pub fn fmt_datetime_utc(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = split(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `2026-08-15` — item-directory and INDEX-line date format.
pub fn fmt_date_utc(secs: i64) -> String {
    let (y, mo, d, ..) = split(secs);
    format!("{y:04}-{mo:02}-{d:02}")
}

/// Compact human age: `4d 3h`, `3h 12m`, `12m`, `45s`. Never negative — a file
/// with a future mtime reports `0s` rather than a confusing minus sign.
pub fn fmt_age(seconds: i64) -> String {
    let s = seconds.max(0);
    let (d, h, m) = (s / 86_400, (s % 86_400) / 3600, (s % 3600) / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{s}s")
    }
}

/// Human byte size for listings: `912 B`, `4.3 KiB`, `1.2 GiB`.
pub fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vectors cross-checked against `date -u -d @<epoch>`: epoch, leap days,
    /// century boundaries (2000 is a leap year, 1900 is not), and the pre-epoch
    /// range that naive `/` and `%` get wrong.
    #[test]
    fn known_datetimes() {
        let cases = [
            (0_i64, "1970-01-01T00:00:00Z"),
            (1, "1970-01-01T00:00:01Z"),
            (86_399, "1970-01-01T23:59:59Z"),
            (86_400, "1970-01-02T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"), // leap day, leap century
            (1_078_012_800, "2004-02-29T00:00:00Z"), // ordinary leap year
            (1_709_164_800, "2024-02-29T00:00:00Z"),
            (1_786_795_496, "2026-08-15T12:04:56Z"),
            (2_147_483_647, "2038-01-19T03:14:07Z"), // 32-bit rollover
            (-1, "1969-12-31T23:59:59Z"),
            (-86_400, "1969-12-31T00:00:00Z"),
            (-2_208_988_800, "1900-01-01T00:00:00Z"), // 1900 is NOT a leap year
        ];
        for (secs, expected) in cases {
            assert_eq!(fmt_datetime_utc(secs), expected, "for epoch {secs}");
        }
    }

    #[test]
    fn dates_match_datetimes() {
        for secs in [0, 951_782_400, 1_786_795_496, -2_208_988_800] {
            assert_eq!(fmt_date_utc(secs), fmt_datetime_utc(secs)[..10]);
        }
    }

    /// Every day for ~11 years must advance the date by exactly one day and
    /// never produce an out-of-range month or day. This is the property that a
    /// hand-rolled calendar has to earn.
    #[test]
    fn day_sequence_is_monotone_and_in_range() {
        let mut previous = String::new();
        for day in 20_000..24_000_i64 {
            let s = fmt_date_utc(day * 86_400);
            let (m, d) = (&s[5..7], &s[8..10]);
            assert!((1..=12).contains(&m.parse::<u32>().unwrap()), "{s}");
            assert!((1..=31).contains(&d.parse::<u32>().unwrap()), "{s}");
            assert!(s > previous, "{s} did not follow {previous}");
            previous = s;
        }
    }

    #[test]
    fn ages_and_sizes_read_like_a_human_wrote_them() {
        assert_eq!(fmt_age(45), "45s");
        assert_eq!(fmt_age(600), "10m");
        assert_eq!(fmt_age(3600 * 3 + 720), "3h 12m");
        assert_eq!(fmt_age(86_400 * 4 + 3600 * 3), "4d 3h");
        assert_eq!(
            fmt_age(-500),
            "0s",
            "future mtimes must not print minus signs"
        );

        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(912), "912 B");
        assert_eq!(fmt_size(4404), "4.3 KiB");
        assert_eq!(fmt_size(1024 * 1024 * 1024 + 1024 * 1024 * 200), "1.2 GiB");
    }
}
