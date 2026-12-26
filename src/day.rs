//! Dates, times and what people type for them.

/// Days since 1 January 1970.
pub fn days(y: i32, m: u32, d: u32) -> i64 {
    let y = y as i64 - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let (yoe, m) = (y.rem_euclid(400), m as i64);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Year, month and day.
pub fn date(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((yoe + era * 400 + i64::from(m <= 2)) as i32, m, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// 0 is Monday.
pub fn weekday(days: i64) -> usize {
    (days + 3).rem_euclid(7) as usize
}

pub const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
pub const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "25", "90s", "1h 30", "1:30:00" and the like, in seconds. A bare number means minutes.
pub fn span(text: &str) -> Option<u32> {
    let text = text.trim().to_lowercase();
    if text.contains(':') {
        let parts: Option<Vec<u32>> = text.split(':').map(|p| p.trim().parse().ok()).collect();
        return match parts?[..] {
            [m, s] if s < 60 => Some(m * 60 + s),
            [h, m, s] if m < 60 && s < 60 => Some(h * 3600 + m * 60 + s),
            _ => None,
        }
        .filter(|s| (1..=360_000).contains(s));
    }
    let (mut total, mut number, mut unit, mut after_hours) = (0u32, String::new(), String::new(), false);
    let mut close = |number: &mut String, unit: &mut String| -> Option<()> {
        if number.is_empty() {
            return unit.trim().is_empty().then_some(());
        }
        let n: u32 = number.parse().ok().filter(|n| *n < 100_000)?;
        total += match unit.trim() {
            "h" | "hr" | "hour" | "hours" => {
                after_hours = true;
                n * 3600
            }
            "" | "m" | "min" | "mins" | "minute" | "minutes" => n * 60,
            "s" | "sec" | "secs" | "second" | "seconds" => n,
            _ => return None,
        };
        number.clear();
        unit.clear();
        Some(())
    };
    for c in text.chars() {
        if c.is_ascii_digit() {
            if !unit.is_empty() || (number.is_empty() && !unit.is_empty()) {
                close(&mut number, &mut unit)?;
            }
            number.push(c);
        } else if !number.is_empty() {
            unit.push(c);
        } else if !c.is_whitespace() {
            return None;
        }
    }
    close(&mut number, &mut unit)?;
    (1..=360_000).contains(&total).then_some(total)
}

/// Takes a time such as "13:00" out of a line. Returns what is left and the minutes since midnight.
pub fn appointment(text: &str) -> Option<(String, Option<u32>)> {
    let mut at = None;
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| {
            let time = w.split_once(':').and_then(|(h, m)| Some((h.parse::<u32>().ok()?, m.parse::<u32>().ok().filter(|_| m.len() == 2)?)));
            match time {
                Some((h, m)) if at.is_none() && h < 24 && m < 60 => {
                    at = Some(h * 60 + m);
                    false
                }
                _ => true,
            }
        })
        .collect();
    let mut left = words.join(" ");
    for tail in [" at", ","] {
        if at.is_some() && left.ends_with(tail) {
            left.truncate(left.len() - tail.len());
        }
    }
    (!left.is_empty()).then_some((left, at))
}

/// "4:05" or "1:04:05".
pub fn short(seconds: f64) -> String {
    let s = seconds.max(0.0) as u32;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_there_and_back() {
        assert_eq!(days(1970, 1, 1), 0);
        assert_eq!((weekday(days(2026, 5, 14)), weekday(days(2024, 2, 29))), (3, 3));
        assert!((-200_000..200_000).step_by(37).all(|d| { let (y, m, n) = date(d); days(y, m, n) == d }));
    }

    #[test]
    fn spans_are_read_as_people_write_them() {
        for (text, s) in [("25", 1500), ("1h 30", 5400), ("1h30m", 5400), ("90s", 90), ("2 min 5 sec", 125), ("1:30", 90), ("1:00:00", 3600)] {
            assert_eq!(span(text), Some(s), "{text}");
        }
        for text in ["", "lunch", "0", "5 apples", "1:75", "-3"] {
            assert_eq!(span(text), None, "{text}");
        }
    }

    #[test]
    fn appointments_keep_their_name() {
        assert_eq!(appointment("lunch 13:00"), Some(("lunch".into(), Some(780))));
        assert_eq!(appointment("9:05 call the bank"), Some(("call the bank".into(), Some(545))));
        assert_eq!(appointment("dinner at 19:00"), Some(("dinner".into(), Some(1140))));
        assert_eq!(appointment("buy milk"), Some(("buy milk".into(), None)));
        assert_eq!(appointment(" 13:00 "), None);
    }
}
