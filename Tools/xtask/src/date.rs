//! Days of the calendar, in UTC: the same answer on every computer.
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// Days since 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date(i64);

impl Date {
    pub fn today() -> Self {
        Self(seconds() / 86_400)
    }

    pub fn after(self, days: i64) -> Self {
        Self(self.0 + days)
    }

    /// Only `YYYY-MM-DD`, and only days that exist.
    pub fn parse(text: &str) -> Option<Self> {
        let shaped = text.len() == 10
            && text.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 => b == b'-',
                _ => b.is_ascii_digit(),
            });
        if !shaped {
            return None;
        }
        let (year, month, day) = (
            text[..4].parse().ok()?,
            text[5..7].parse().ok()?,
            text[8..].parse().ok()?,
        );
        let date = Self::of(year, month, day);
        (date.to_string() == text).then_some(date)
    }

    // Howard Hinnant's algorithms for the proleptic Gregorian calendar.
    fn of(year: i64, month: i64, day: i64) -> Self {
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let of_era = year.rem_euclid(400);
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        Self(era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let days = self.0 + 719_468;
        let era = days.div_euclid(146_097);
        let of_era = days.rem_euclid(146_097);
        let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let shifted = (5 * of_year + 2) / 153;
        let day = of_year - (153 * shifted + 2) / 5 + 1;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        let year = year + era * 400 + i64::from(month <= 2);
        write!(out, "{year:04}-{month:02}-{day:02}")
    }
}

fn seconds() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// `2026-12-31T01:02:03Z`
pub fn timestamp() -> String {
    let now = seconds();
    let (hour, minute, second) = (now / 3600 % 24, now / 60 % 60, now % 60);
    format!("{}T{hour:02}:{minute:02}:{second:02}Z", Date(now / 86_400))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_that_exist() {
        assert_eq!(Date::parse("1970-01-01"), Some(Date(0)));
        assert_eq!(Date::parse("2000-03-01"), Some(Date(11_017)));
        let leap = Date::parse("2028-02-28").unwrap();
        assert_eq!(leap.after(1).to_string(), "2028-02-29");
        assert_eq!(leap.after(2).to_string(), "2028-03-01");
        assert_eq!(
            Date::parse("2026-12-30").unwrap().after(90).to_string(),
            "2027-03-30"
        );
        for wrong in [
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-01-00",
            "20261230",
            "2026-1-01",
            "+026-01-01",
            "",
        ] {
            assert_eq!(Date::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn every_day_of_four_centuries_is_read_as_written() {
        let start = Date::parse("1900-01-01").unwrap();
        for days in 0..146_097 {
            let date = start.after(days);
            assert_eq!(Date::parse(&date.to_string()), Some(date));
        }
    }

    #[test]
    fn a_timestamp_begins_with_the_day() {
        let now = timestamp();
        assert_eq!(now.len(), 20);
        assert!(Date::parse(&now[..10]).is_some());
    }
}
