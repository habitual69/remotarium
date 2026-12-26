//! Numbers and dates as people read them.
use jiff::{Timestamp, civil::Date, tz::TimeZone};

pub fn size(bytes: i64) -> String {
    if bytes < 0 {
        return String::new();
    }
    let mut value = bytes as f64;
    let units = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut unit = 0;
    while value >= 999.5 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 99.95 {
        format!("{value:.0} {}", units[unit])
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

pub fn speed(bytes_per_second: f64) -> String {
    format!("{}/s", size(bytes_per_second as i64))
}

pub fn eta(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s {
        0..60 => format!("{s} s left"),
        60..3600 => format!("{} min left", s.div_ceil(60)),
        3600..172_800 => format!("{} h {} min left", s / 3600, s % 3600 / 60),
        _ => format!("{} days left", s / 86_400),
    }
}

pub fn seconds(time: &str) -> Option<i64> {
    let t = time.parse::<Timestamp>().ok()?.as_second();
    // Services without folder dates send a year-2000 or year-1 placeholder.
    (t > 946_684_800).then_some(t)
}

pub fn date(second: i64) -> String {
    local(second, "%d %b %Y")
}
pub fn date_time(second: i64) -> String {
    local(second, "%d %b %Y, %H:%M")
}

/// For narrow lists: the day, and the time on it.
pub fn day_and_time(second: i64, today: Date) -> (String, String) {
    let day = local(second, "%Y-%m-%d");
    let day = match day == today.to_string() {
        true => "Today".into(),
        false => local(second, "%-d %b"),
    };
    (day, local(second, "%H:%M"))
}

fn local(second: i64, pattern: &str) -> String {
    let Ok(t) = Timestamp::from_second(second) else {
        return String::new();
    };
    let t = t.to_zoned_datetime(TimeZone::system());
    t.strftime(pattern).to_string()
}

/// `1 file`, `2 files`.
pub fn count(n: usize, noun: &str) -> String {
    let text = n.to_string();
    // Group thousands: 50,000.
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i > 0 && (text.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} {noun}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_naturally() {
        let sizes = [0, 999, 1000, 1536, 4_300_000, 1 << 30, 3 << 40].map(size);
        assert_eq!(
            sizes,
            [
                "0 B", "999 B", "1.0 KB", "1.5 KB", "4.1 MB", "1.0 GB", "3.0 TB"
            ]
        );
        assert_eq!(size(-1), "");
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(50_000, "item"), "50,000 items");
        let etas = [5.0, 61.0, 3700.0].map(eta);
        assert_eq!(etas, ["5 s left", "2 min left", "1 h 1 min left"]);
    }

    #[test]
    fn placeholder_dates_are_hidden() {
        assert_eq!(seconds("0001-01-01T00:00:00Z"), None);
        assert_eq!(seconds("2000-01-01T00:00:00.000000000Z"), None);
        assert_eq!(
            seconds("2026-12-25T05:30:00.123456789+05:30"),
            Some(1_798_156_800)
        );
    }
}
