//! 顶栏时区时钟偏移换算：按 IANA 标识与夏令时规则输出 `HH:MM`。

use std::time::{SystemTime, UNIX_EPOCH};
use time::{Month, OffsetDateTime};

/// 按 IANA 时区标识计算 `HH:MM` 顶栏时钟文本（含常见夏令时与 `Etc/GMT±N` / `UTC±HH[:MM]`）。
pub fn format_clock_hm_for_tz(time: SystemTime, iana: &str) -> String {
    let unix_secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let offset_secs = i64::from(iana_offset_minutes(iana, unix_secs)) * 60;
    let day_secs = (unix_secs + offset_secs).rem_euclid(86_400);
    format!("{:02}:{:02}", day_secs / 3600, (day_secs % 3600) / 60)
}

fn iana_offset_minutes(iana: &str, unix_secs: i64) -> i32 {
    let tz = iana.trim();
    if let Some(fixed) = parse_fixed_offset(tz) {
        return fixed;
    }
    match tz {
        "UTC" | "Etc/UTC" | "Etc/GMT" | "GMT" => 0,
        "Asia/Shanghai" | "Asia/Chongqing" | "Asia/Hong_Kong" | "Asia/Taipei"
        | "Asia/Singapore" | "Asia/Kuala_Lumpur" | "Asia/Manila" | "Australia/Perth" => 480,
        "Asia/Tokyo" | "Asia/Seoul" => 540,
        "Asia/Kolkata" | "Asia/Calcutta" | "Asia/Colombo" => 330,
        "Asia/Kathmandu" => 345,
        "Asia/Bangkok" | "Asia/Ho_Chi_Minh" | "Asia/Jakarta" => 420,
        "Asia/Dubai" | "Asia/Muscat" | "Asia/Baku" => 240,
        "Asia/Riyadh" | "Asia/Qatar" | "Europe/Moscow" | "Europe/Istanbul" | "Africa/Nairobi" => {
            180
        }
        "Asia/Karachi" | "Asia/Tashkent" => 300,
        "Asia/Dhaka" | "Asia/Almaty" => 360,
        "Asia/Yangon" => 390,
        "Asia/Tehran" => 210,
        "America/Sao_Paulo" | "America/Argentina/Buenos_Aires" => -180,
        "America/Phoenix" => -420,
        "Pacific/Honolulu" => -600,
        "Africa/Lagos" => 60,
        "Africa/Johannesburg" | "Africa/Cairo" => 120,
        "Australia/Brisbane" => 600,
        "America/New_York" | "America/Toronto" | "America/Detroit" => us_dst(-300, unix_secs),
        "America/Chicago" | "America/Winnipeg" => us_dst(-360, unix_secs),
        "America/Denver" | "America/Edmonton" => us_dst(-420, unix_secs),
        "America/Los_Angeles" | "America/Vancouver" => us_dst(-480, unix_secs),
        "America/Anchorage" => us_dst(-540, unix_secs),
        "Europe/London" | "Europe/Dublin" | "Europe/Lisbon" => eu_dst(0, unix_secs),
        "Europe/Paris" | "Europe/Berlin" | "Europe/Amsterdam" | "Europe/Brussels"
        | "Europe/Madrid" | "Europe/Rome" | "Europe/Zurich" | "Europe/Vienna" | "Europe/Warsaw"
        | "Europe/Stockholm" | "Europe/Prague" => eu_dst(60, unix_secs),
        "Europe/Athens" | "Europe/Helsinki" | "Europe/Bucharest" | "Europe/Kyiv" => {
            eu_dst(120, unix_secs)
        }
        "Australia/Sydney" | "Australia/Melbourne" | "Australia/Hobart" => {
            south_dst(600, unix_secs)
        }
        "Australia/Adelaide" => south_dst(570, unix_secs),
        "Pacific/Auckland" => south_dst(720, unix_secs),
        _ => 0,
    }
}

fn parse_fixed_offset(tz: &str) -> Option<i32> {
    if let Some(rest) = tz.strip_prefix("Etc/GMT") {
        let hours: i32 = rest.parse().ok()?;
        return Some(-hours * 60);
    }
    let rest = tz
        .strip_prefix("UTC")
        .or_else(|| tz.strip_prefix("GMT"))
        .unwrap_or(tz);
    let (sign, body) = match rest.as_bytes().first()? {
        b'+' => (1, &rest[1..]),
        b'-' => (-1, &rest[1..]),
        _ => return None,
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?),
        None => (body.parse::<i32>().ok()?, 0),
    };
    (h <= 14 && m < 60).then_some(sign * (h * 60 + m))
}

fn us_dst(std_min: i32, unix_secs: i64) -> i32 {
    let Ok(dt) = OffsetDateTime::from_unix_timestamp(unix_secs + i64::from(std_min) * 60) else {
        return std_min;
    };
    let in_dst = match dt.month() as u8 {
        4..=10 => true,
        3 => {
            let sun2 = nth_sunday(dt.year(), Month::March, 2);
            dt.day() > sun2 || (dt.day() == sun2 && dt.hour() >= 2)
        }
        11 => {
            let sun1 = nth_sunday(dt.year(), Month::November, 1);
            dt.day() < sun1 || (dt.day() == sun1 && dt.hour() < 1)
        }
        _ => false,
    };
    if in_dst {
        std_min + 60
    } else {
        std_min
    }
}

fn eu_dst(std_min: i32, unix_secs: i64) -> i32 {
    let Ok(dt) = OffsetDateTime::from_unix_timestamp(unix_secs) else {
        return std_min;
    };
    let in_dst = match dt.month() as u8 {
        4..=9 => true,
        3 => {
            let last = last_sunday(dt.year(), Month::March);
            dt.day() > last || (dt.day() == last && dt.hour() >= 1)
        }
        10 => {
            let last = last_sunday(dt.year(), Month::October);
            dt.day() < last || (dt.day() == last && dt.hour() < 1)
        }
        _ => false,
    };
    if in_dst {
        std_min + 60
    } else {
        std_min
    }
}

fn south_dst(std_min: i32, unix_secs: i64) -> i32 {
    let Ok(dt) = OffsetDateTime::from_unix_timestamp(unix_secs + i64::from(std_min) * 60) else {
        return std_min;
    };
    let in_dst = match dt.month() as u8 {
        1..=3 | 11..=12 => true,
        4 => dt.day() < nth_sunday(dt.year(), Month::April, 1),
        10 => dt.day() >= nth_sunday(dt.year(), Month::October, 1),
        _ => false,
    };
    if in_dst {
        std_min + 60
    } else {
        std_min
    }
}

fn nth_sunday(year: i32, month: Month, nth: u8) -> u8 {
    let first = time::Date::from_calendar_date(year, month, 1).ok();
    let offset = first.map_or(0, |d| (7 - d.weekday().number_days_from_sunday()) % 7);
    1 + offset + (nth - 1) * 7
}

fn last_sunday(year: i32, month: Month) -> u8 {
    let days = month.length(year);
    let last = time::Date::from_calendar_date(year, month, days).ok();
    days - last.map_or(0, |d| d.weekday().number_days_from_sunday())
}

#[cfg(test)]
mod tests {
    use super::format_clock_hm_for_tz;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn clock_formats_with_iana_offset_and_dst() {
        // 2026-01-15 12:00:00 UTC（北半球冬季标准时）
        let winter = UNIX_EPOCH + Duration::from_secs(1_768_478_400);
        assert_eq!(format_clock_hm_for_tz(winter, "UTC"), "12:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Asia/Shanghai"), "20:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Asia/Tokyo"), "21:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Asia/Kolkata"), "17:30");
        assert_eq!(format_clock_hm_for_tz(winter, "America/New_York"), "07:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Europe/London"), "12:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Etc/GMT-8"), "20:00");

        // 2026-07-15 12:00:00 UTC（北半球夏季夏令时）
        let summer = UNIX_EPOCH + Duration::from_secs(1_784_116_800);
        assert_eq!(format_clock_hm_for_tz(summer, "America/New_York"), "08:00");
        assert_eq!(format_clock_hm_for_tz(summer, "Europe/London"), "13:00");
        assert_eq!(format_clock_hm_for_tz(summer, "Asia/Shanghai"), "20:00");
    }
}
