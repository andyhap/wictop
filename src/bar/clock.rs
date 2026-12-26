//! Clock: strftime-style format with day and month names in the user's Windows language.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{
    GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, ENUM_DATE_FORMATS_FLAGS,
    LOCALE_IFIRSTDAYOFWEEK, TIME_FORMAT_FLAGS,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::system::from_wide;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Name {
    Day,
    DayLong,
    Month,
    MonthLong,
    Meridiem,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Moment {
    pub year: u16,
    /// 1..=12
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millis: u16,
}

/// %a %A %d %e %b %B %m %Y %H %M %S %I %p %%; other codes are written as they are.
pub fn format(pattern: &str, m: &Moment, name: &dyn Fn(Name) -> String) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let Some(code) = chars.next() else {
            out.push('%');
            break;
        };
        let hour12 = match m.hour % 12 {
            0 => 12,
            h => h,
        };
        match code {
            'a' => out += &name(Name::Day),
            'A' => out += &name(Name::DayLong),
            'b' => out += &name(Name::Month),
            'B' => out += &name(Name::MonthLong),
            'p' => out += &name(Name::Meridiem),
            'd' => out += &format!("{:02}", m.day),
            'e' => out += &format!("{:>2}", m.day),
            'm' => out += &format!("{:02}", m.month),
            'Y' => out += &m.year.to_string(),
            'H' => out += &format!("{:02}", m.hour),
            'M' => out += &format!("{:02}", m.minute),
            'S' => out += &format!("{:02}", m.second),
            'I' => out += &format!("{hour12:02}"),
            '%' => out.push('%'),
            other => {
                out.push('%');
                out.push(other);
            }
        }
    }
    out
}

/// Splits a clock pattern into (date, time) without changing the user's pattern text: the time part spans
/// the first time code (%H %I %M %S %p) through the last one, the rest (trimmed) = date. No time code
/// -> default time `%H:%M`; no date code -> default date `%a %d %b`.
pub fn split(pattern: &str) -> (String, String) {
    let chars: Vec<char> = pattern.chars().collect();
    let (mut first, mut last) = (None, None);
    let mut i = 0;
    while i + 1 < chars.len() {
        if chars[i] == '%' {
            if matches!(chars[i + 1], 'H' | 'I' | 'M' | 'S' | 'p') {
                first.get_or_insert(i);
                last = Some(i + 2);
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    let (time, rest) = match (first, last) {
        (Some(a), Some(b)) => {
            let time: String = chars[a..b].iter().collect();
            let rest: String = chars[..a].iter().chain(&chars[b..]).collect();
            (time, rest)
        }
        _ => ("%H:%M".to_string(), pattern.to_string()),
    };
    let has_date = rest.as_bytes().windows(2).any(|w| {
        w[0] == b'%' && matches!(w[1], b'a' | b'A' | b'b' | b'B' | b'd' | b'e' | b'm' | b'Y')
    });
    let date = if has_date {
        rest.trim_matches(|c: char| c.is_whitespace() || ",;-|/·•".contains(c))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        "%a %d %b".to_string()
    };
    (date, time)
}

pub fn shows_seconds(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '%' && chars.next() == Some('S') {
            return true;
        }
    }
    false
}

/// Milliseconds until the next minute (or second) change, plus a small margin.
pub fn until_next(m: &Moment, seconds: bool) -> u32 {
    let into = m.millis as u32 + if seconds { 0 } else { m.second as u32 * 1000 };
    let period = if seconds { 1000 } else { 60_000 };
    period - into.min(period - 1) + 15
}

pub fn now() -> (Moment, SYSTEMTIME) {
    // SAFETY: no preconditions.
    let t = unsafe { GetLocalTime() };
    let m = Moment {
        year: t.wYear,
        month: t.wMonth as u8,
        day: t.wDay as u8,
        hour: t.wHour as u8,
        minute: t.wMinute as u8,
        second: t.wSecond as u8,
        millis: t.wMilliseconds,
    };
    (m, t)
}

/// Current clock text with names in the user's language.
pub fn text(pattern: &str) -> String {
    let (m, t) = now();
    format(pattern, &m, &|n| locale_name(n, &t))
}

/// "Desember 2026": month name in the user's Windows language + year. For the Calendar tab.
pub fn month_title(year: i32, month: u32) -> String {
    let t = SYSTEMTIME {
        wYear: year.clamp(1601, 9999) as u16,
        wMonth: month.clamp(1, 12) as u16,
        wDay: 1,
        ..Default::default()
    };
    let mut name = locale_name(Name::MonthLong, &t);
    if name.is_empty() {
        const ENGLISH: [&str; 12] = [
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
        name = ENGLISH[month.clamp(1, 12) as usize - 1].into();
    }
    format!("{name} {year}")
}

/// Short day name in the user's Windows language; `weekday` 0 = Sunday .. 6 = Saturday.
pub fn weekday_name(weekday: u32) -> String {
    let weekday = weekday.min(6);
    // 1 January 2023 = Sunday; Windows derives the weekday from the date.
    let t = SYSTEMTIME {
        wYear: 2023,
        wMonth: 1,
        wDay: 1 + weekday as u16,
        wDayOfWeek: weekday as u16,
        ..Default::default()
    };
    let name = locale_name(Name::Day, &t);
    if name.is_empty() {
        ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][weekday as usize].into()
    } else {
        name
    }
}

/// Start of the week per Windows (`LOCALE_IFIRSTDAYOFWEEK`): 0 = Monday .. 6 = Sunday; None on failure.
pub fn first_day_of_week() -> Option<u32> {
    let mut out = [0u16; 8];
    // SAFETY: local buffer; null locale = user default.
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut out)) };
    if n <= 0 {
        return None;
    }
    from_wide(&out).trim().parse().ok()
}

fn locale_name(name: Name, t: &SYSTEMTIME) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: the buffer and SYSTEMTIME live for the duration of the call; null locale = user default.
    let n = unsafe {
        match name {
            Name::Meridiem => GetTimeFormatEx(
                PCWSTR::null(),
                TIME_FORMAT_FLAGS(0),
                Some(t),
                w!("tt"),
                Some(&mut buffer),
            ),
            _ => GetDateFormatEx(
                PCWSTR::null(),
                ENUM_DATE_FORMATS_FLAGS(0),
                Some(t),
                match name {
                    Name::Day => w!("ddd"),
                    Name::DayLong => w!("dddd"),
                    Name::Month => w!("MMM"),
                    _ => w!("MMMM"),
                },
                Some(&mut buffer),
                PCWSTR::null(),
            ),
        }
    };
    let text = if n > 0 {
        from_wide(&buffer)
    } else {
        String::new()
    };
    match (name, text.is_empty()) {
        (Name::Meridiem, true) => if t.wHour < 12 { "AM" } else { "PM" }.into(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english(n: Name) -> String {
        match n {
            Name::Day => "Fri",
            Name::DayLong => "Friday",
            Name::Month => "Dec",
            Name::MonthLong => "December",
            Name::Meridiem => "PM",
        }
        .into()
    }

    const M: Moment = Moment {
        year: 2026,
        month: 12,
        day: 4,
        hour: 13,
        minute: 5,
        second: 9,
        millis: 250,
    };

    #[test]
    fn default_format() {
        assert_eq!(format("%a %d %b  %H:%M", &M, &english), "Fri 04 Dec  13:05");
    }

    #[test]
    fn every_code() {
        assert_eq!(
            format("%A|%e|%B|%m|%Y|%S|%I %p|%%|%q|%", &M, &english),
            "Friday| 4|December|12|2026|09|01 PM|%|%q|%"
        );
        let midnight = Moment { hour: 0, ..M };
        assert_eq!(format("%I", &midnight, &english), "12");
    }

    #[test]
    fn schedule() {
        assert!(!shows_seconds("%H:%M %%S"));
        assert!(shows_seconds("%H:%M:%S"));
        assert_eq!(until_next(&M, false), 60_000 - 9_250 + 15);
        assert_eq!(until_next(&M, true), 750 + 15);
        let late = Moment {
            second: 59,
            millis: 999,
            ..M
        };
        assert_eq!(until_next(&late, false), 1 + 15);
    }
}

#[cfg(test)]
mod split_tests {
    use super::split;

    #[test]
    fn splits_default_pattern() {
        assert_eq!(
            split("%a %d %b  %H:%M"),
            ("%a %d %b".to_string(), "%H:%M".to_string())
        );
    }

    #[test]
    fn keeps_custom_time_and_fills_missing_parts() {
        assert_eq!(
            split("%H:%M:%S"),
            ("%a %d %b".to_string(), "%H:%M:%S".to_string())
        );
        assert_eq!(
            split("%I:%M %p, %A %e"),
            ("%A %e".to_string(), "%I:%M %p".to_string())
        );
        assert_eq!(
            split("%a %d %b"),
            ("%a %d %b".to_string(), "%H:%M".to_string())
        );
    }
}
