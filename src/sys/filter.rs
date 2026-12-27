//! What people may add to the words they look for: `ext:rs`, `size:>10mb`, `date:today`.

use crate::day;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};

const DAY: u64 = 864_000_000_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Endings in small letters, of which a file has one.
    pub exts: Vec<Box<str>>,
    /// From and to, both included.
    pub size: Option<(u64, u64)>,
    /// The same in the time of Windows: 100 ns since 1601.
    pub date: Option<(u64, u64)>,
}

impl Filter {
    pub fn none(&self) -> bool {
        self.exts.is_empty() && !self.facts()
    }

    /// Whether the name alone does not tell.
    pub fn facts(&self) -> bool {
        self.size.is_some() || self.date.is_some()
    }

    /// Whether a file or folder has the size and the time.
    pub fn fits(&self, dir: bool, size: u64, time: u64) -> bool {
        let within = |r: Option<(u64, u64)>, n: u64| r.is_none_or(|(a, b)| (a..=b).contains(&n));
        !(dir && (self.size.is_some() || !self.exts.is_empty())) && within(self.size, size) && within(self.date, time)
    }

    pub fn has(&self, ext: &str) -> bool {
        self.exts.is_empty() || self.exts.iter().any(|e| **e == *ext)
    }

    /// Takes the filters out of what was typed. What is not finished yet, like `size:`, stays
    /// among the words if `strict`, as it may be meant. In quotes nothing is a filter.
    pub fn split(typed: &str, strict: bool) -> (String, Self) {
        let typed = typed.trim();
        if let Some(text) = typed.strip_prefix('"') {
            return (text.strip_suffix('"').unwrap_or(text).into(), Self::default());
        }
        // Asking for the time costs something, and most words need none.
        if !typed.contains(':') {
            return (typed.into(), Self::default());
        }
        Self::split_at(typed, strict, now(), &begins)
    }

    fn split_at(typed: &str, strict: bool, now: u64, begins: &dyn Fn(i64) -> u64) -> (String, Self) {
        let mut out = Self::default();
        let words: Vec<&str> = typed
            .split(' ')
            .filter(|w| {
                let Some((key, value)) = w.split_once(':') else { return true };
                let value = value.to_lowercase();
                let known = match key.to_ascii_lowercase().as_str() {
                    "ext" => {
                        let all = value.split([',', ';']).map(|e| e.trim_start_matches(['*', '.'])).filter(|e| !e.is_empty()).map(Box::from).collect::<Vec<_>>();
                        let some = !all.is_empty();
                        out.exts.extend(all);
                        some
                    }
                    "size" => size(&value).map(|s| out.size = Some(meet(out.size, s))).is_some(),
                    "date" => date(&value, now, begins).map(|d| out.date = Some(meet(out.date, d))).is_some(),
                    _ => return true,
                };
                !known && strict
            })
            .collect();
        (words.join(" ").trim().into(), out)
    }
}

/// `size:>1mb size:<5mb` means both.
fn meet(a: Option<(u64, u64)>, b: (u64, u64)) -> (u64, u64) {
    a.map_or(b, |a| (a.0.max(b.0), a.1.min(b.1)))
}

/// A range from what stands there: `>x`, `<x`, `x..y` or `x`, where `one` says from where to
/// where a single one goes.
fn range(v: &str, one: impl Fn(&str) -> Option<(u64, u64)>) -> Option<(u64, u64)> {
    if let Some((a, b)) = v.split_once("..") {
        return Some((if a.is_empty() { 0 } else { one(a)?.0 }, if b.is_empty() { u64::MAX } else { one(b)?.1 }));
    }
    Some(match v.as_bytes() {
        [b'>', b'=', ..] => (one(&v[2..])?.0, u64::MAX),
        [b'<', b'=', ..] => (0, one(&v[2..])?.1),
        [b'>', ..] => (one(&v[1..])?.1.saturating_add(1), u64::MAX),
        [b'<', ..] => (0, one(&v[1..])?.0.checked_sub(1)?),
        _ => one(v)?,
    })
}

fn size(v: &str) -> Option<(u64, u64)> {
    if v == "empty" {
        return Some((0, 0));
    }
    let single = !v.contains(['<', '>']) && !v.contains("..");
    range(v, |t| {
        let digits = t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len());
        let n: f64 = t[..digits].parse().ok()?;
        let unit = match &t[digits..] {
            "" | "b" => 1u64,
            "k" | "kb" => 1 << 10,
            "m" | "mb" => 1 << 20,
            "g" | "gb" => 1 << 30,
            "t" | "tb" => 1 << 40,
            _ => return None,
        };
        let from = (n * unit as f64) as u64;
        // "2mb" alone is what is shown as 2 MB, and nobody has exactly that.
        Some(if single { (from.saturating_sub(if n >= 1. { unit / 2 } else { 0 }), from + unit / 2) } else { (from, from) })
    })
}

fn date(v: &str, now: u64, begins: &dyn Fn(i64) -> u64) -> Option<(u64, u64)> {
    let today = (0..3).map(|i| (now / DAY) as i64 - 134_774 + 1 - i).find(|d| begins(*d) <= now)?;
    // From the beginning of one day to the end of another.
    let days = |a: i64, b: i64| (begins(a), begins(b + 1) - 1);
    let ago = |n: u64| Some((now.saturating_sub(n), u64::MAX));
    match v {
        "today" => return Some((begins(today), u64::MAX)),
        "yesterday" => return Some(days(today - 1, today - 1)),
        "week" => return Some((begins(today - 6), u64::MAX)),
        "month" => return Some((begins(today - 29), u64::MAX)),
        "year" => return Some((begins(today - 364), u64::MAX)),
        _ => {}
    }
    // "3d": in the last three days.
    if let Some((n, unit)) = v.char_indices().last().and_then(|(i, c)| Some((v[..i].parse::<u32>().ok()? as u64, c))) {
        match unit {
            'h' => return ago(n * DAY / 24),
            'd' => return ago(n * DAY),
            'w' => return ago(n * 7 * DAY),
            _ => {}
        }
    }
    range(v, |t| {
        let parts: Vec<u32> = t.split(['-', '.', '/']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
        let year = |y: u32| (1980..2200).contains(&y).then_some(y as i32);
        let first = |y: i32, m: u32| if m > 12 { day::days(y + 1, 1, 1) } else { day::days(y, m, 1) };
        Some(match parts[..] {
            [y] => (begins(first(year(y)?, 1)), begins(first(year(y)?, 13)) - 1),
            [y, m @ 1..=12] => (begins(first(year(y)?, m)), begins(first(year(y)?, m + 1)) - 1),
            [y, m @ 1..=12, d @ 1..=31] => {
                let n = day::days(year(y)?, m, d);
                days(n, n)
            }
            _ => return None,
        })
    })
}

fn now() -> u64 {
    super::disk::now().max(0) as u64
}

/// When a day begins at this place, counted from 1970.
fn begins(day: i64) -> u64 {
    let plain = ((day + 134_774).max(0) as u64) * DAY;
    let ft = |t: u64| FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut here, mut utc, mut out) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    let done = unsafe { FileTimeToSystemTime(&ft(plain), &mut here).and_then(|_| TzSpecificLocalTimeToSystemTime(None, &here, &mut utc)).and_then(|_| SystemTimeToFileTime(&utc, &mut out)) };
    done.map_or(plain, |_| (out.dwHighDateTime as u64) << 32 | out.dwLowDateTime as u64)
}

/// The day it is at this place, for tests of the clock.
#[cfg(test)]
fn day_of(t: u64) -> (u16, u16, u16, u16) {
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe { FileTimeToSystemTime(&ft, &mut utc).and_then(|_| SystemTimeToTzSpecificLocalTime(None, &utc, &mut here)) }.unwrap();
    (here.wYear, here.wMonth, here.wDay, here.wHour * 60 + here.wMinute)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sunday, 27 December 2026, at noon, two hours east of London.
    fn at(typed: &str, strict: bool) -> (String, Filter) {
        let begins = |d: i64| (d + 134_774) as u64 * DAY - DAY / 12;
        Filter::split_at(typed, strict, begins(day::days(2026, 12, 27)) + DAY / 2, &begins)
    }

    fn since(typed: &str) -> (f64, f64) {
        let d = at(typed, false).1.date.unwrap();
        let first = (day::days(2026, 12, 27) + 134_774) as u64 * DAY - DAY / 12;
        let days = |t: u64| (t as f64 - first as f64) / DAY as f64;
        (days(d.0), if d.1 == u64::MAX { f64::INFINITY } else { days(d.1 + 1) })
    }

    #[test]
    fn filters_come_out_of_the_words() {
        let (text, f) = at("Report ext:PDF,.docx size:>10mb final", false);
        assert_eq!((text.as_str(), f.exts.len(), f.size), ("Report final", 2, Some(((10 << 20) + 1, u64::MAX))));
        assert!(f.has("pdf") && f.has("docx") && !f.has("txt") && !f.has(""));
        // Half of a filter is no word of a name, but it may be in a text.
        assert_eq!(at("a size: date:tod ext:", false), ("a".into(), Filter::default()));
        assert_eq!(at("a size: date:tod", true).0, "a size: date:tod");
        assert_eq!(at("fn main():  ext:rs", true), ("fn main():".into(), Filter { exts: vec!["rs".into()], ..Default::default() }));
        assert_eq!(Filter::split("\"ext:rs\"", false), ("ext:rs".into(), Filter::default()));
    }

    #[test]
    fn sizes() {
        let s = |v: &str| at(&format!("size:{v}"), false).1.size;
        assert_eq!([s("<1k"), s(">=2MB"), s("1kb..2kb"), s("empty")], [Some((0, 1023)), Some((2 << 20, u64::MAX)), Some((1024, 2048)), Some((0, 0))]);
        assert!(s("2mb").is_some_and(|(a, b)| a < 2 << 20 && b > 2 << 20 && a > 1 << 20));
        assert_eq!([s(">"), s("big"), s("..x"), s("<0")], [None; 4]);
        assert_eq!(at("size:>1mb size:<2mb", false).1.size, Some(((1 << 20) + 1, (2 << 20) - 1)));
    }

    #[test]
    fn dates() {
        assert_eq!([since("date:today"), since("date:yesterday"), since("date:week")], [(0., f64::INFINITY), (-1., 0.), (-6., f64::INFINITY)]);
        assert_eq!([since("date:2026-12-24"), since("date:2026-12"), since("date:2026")], [(-3., -2.), (-26., 5.), (-360., 5.)]);
        assert_eq!([since("date:>2026-12-24"), since("date:2026-12-20..2026-12-21"), since("date:2d")], [(-2., f64::INFINITY), (-7., -5.), (-1.5, f64::INFINITY)]);
        assert_eq!(at("date:2026-13 date:13 date:x", false).1, Filter::default());
    }

    #[test]
    fn days_begin_at_midnight_here() {
        for d in [day::days(2026, 1, 15), day::days(2026, 7, 15)] {
            let (y, m, n) = day::date(d);
            assert_eq!(day_of(begins(d)), (y as u16, m as u16, n as u16, 0));
        }
        let f = Filter::split("date:today", false).1;
        assert!(f.fits(false, 0, now()) && !f.fits(false, 0, now() - DAY) && f.fits(true, 0, now()));
    }
}
