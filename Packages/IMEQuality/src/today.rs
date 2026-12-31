//! The date and the commit that a record names.
use crate::error::{Error, Result};
use std::{
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// Today in UTC, as 2026-12-31.
pub fn date() -> String {
    civil((seconds() / 86_400) as i64)
}

/// This second in UTC, as 2026-12-31T23:59:59+00:00.
pub fn now() -> String {
    let all = seconds();
    let (date, of_day) = (civil((all / 86_400) as i64), all % 86_400);
    let (hour, minute, second) = (of_day / 3_600, of_day / 60 % 60, of_day % 60);
    format!("{date}T{hour:02}:{minute:02}:{second:02}+00:00")
}

/// This moment in UTC for the name of a file, as 20261231T235959000001.
pub fn stamp() -> String {
    let part = SystemTime::now().duration_since(UNIX_EPOCH);
    let part = part.map_or(0, |time| time.subsec_micros());
    let plain = now().replace(['-', ':'], "");
    format!("{}{part:06}", plain.trim_end_matches("+0000"))
}

/// The date of a day counted from 1970-01-01, in the Gregorian calendar.
fn civil(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn commit(root: &Path) -> Result<String> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output();
    output
        .ok()
        .filter(|done| done.status.success())
        .and_then(|done| String::from_utf8(done.stdout).ok())
        .map(|text| text.trim().to_owned())
        .ok_or_else(|| Error::Unusable("git did not say which commit this is".into()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn days_are_dates() {
        for (days, date) in [
            (0, "1970-01-01"),
            (11_016, "2000-02-29"),
            (20_818, "2026-12-31"),
        ] {
            assert_eq!(super::civil(days), date);
        }
    }
}
