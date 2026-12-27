//! Times in UTC, for files and names.

/// Seconds since 1970.
#[cfg(target_family = "wasm")]
pub fn now() -> Result<u64, String> {
    Ok(super::clock::now().as_secs())
}

/// Seconds since 1970.
#[cfg(not(target_family = "wasm"))]
pub fn now() -> Result<u64, String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.map_err(|_| "the system clock is before 1970; set it and try again")?;
    Ok(since.as_secs())
}

/// Year, month and day of a day number counted from 1970-01-01.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "a day number from any u64 of seconds is far below what could overflow"
)]
fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A UTC time as "2026-01-31T09:05:00Z".
pub fn utc(seconds: u64) -> String {
    let (year, month, day) = date((seconds / 86_400) as i64);
    let of_day = seconds % 86_400;
    let (hour, minute, second) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The same for a file name: "20260131-090500".
pub fn stamp(seconds: u64) -> String {
    let digits = utc(seconds).replace(['-', ':', 'Z'], "");
    digits.replace('T', "-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_times() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_798_761_599), "2026-12-31T23:59:59Z");
        assert_eq!(utc(1_798_761_600), "2027-01-01T00:00:00Z");
        assert_eq!(stamp(951_782_400), "20000229-000000");
    }
}
