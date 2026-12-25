//! 顶栏时区时钟偏移换算：委托 `jiff` 内置 IANA tzdb 输出精确 `HH:MM` 与 `YYYY-MM-DD HH:MM:SS`。

use crate::fly::panel::timezone::alias;
use jiff::{Timestamp, tz::TimeZone};
use std::time::{SystemTime, UNIX_EPOCH};

/// 按 IANA 时区标识计算 `HH:MM` 顶栏时钟文本（含完整夏令时、`Etc/GMT±N` 与 `UTC±HH[:MM]`）。
pub fn format_clock_hm_for_tz(time: SystemTime, iana: &str) -> String {
    let unix_secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    if let Ok((_, zone)) = alias::normalize_iana(iana) {
        if let Ok(ts) = Timestamp::from_second(unix_secs) {
            let dt = zone.to_datetime(ts);
            return format!("{:02}:{:02}", dt.hour(), dt.minute());
        }
    }
    let offset_secs = i64::from(parse_fixed_offset(iana.trim()).unwrap_or(0)) * 60;
    let day_secs = (unix_secs + offset_secs).rem_euclid(86_400);
    format!("{:02}:{:02}", day_secs / 3600, (day_secs % 3600) / 60)
}

/// 按 IANA 时区标识计算 `YYYY-MM-DD HH:MM:SS` 顶栏完整时钟文本（含完整夏令时、`Etc/GMT±N` 与 `UTC±HH[:MM]`）。
pub fn format_clock_full_for_tz(time: SystemTime, iana: &str) -> String {
    let unix_secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    if let Ok((_, zone)) = alias::normalize_iana(iana) {
        if let Ok(ts) = Timestamp::from_second(unix_secs) {
            let dt = zone.to_datetime(ts);
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute(),
                dt.second()
            );
        }
    }
    let offset_secs = i64::from(parse_fixed_offset(iana.trim()).unwrap_or(0)) * 60;
    if let Ok(ts) = Timestamp::from_second(unix_secs.saturating_add(offset_secs)) {
        let dt = TimeZone::UTC.to_datetime(ts);
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            dt.year(),
            dt.month(),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second()
        );
    }
    format_clock_hm_for_tz(time, iana)
}

fn parse_fixed_offset(tz: &str) -> Option<i32> {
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

#[cfg(test)]
mod tests {
    use super::{format_clock_full_for_tz, format_clock_hm_for_tz};
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn panel_clock_preserves_the_instant_across_iana_aliases() {
        for base in [1_768_478_400, 1_784_116_800] {
            for hour in 0..24 {
                let at = UNIX_EPOCH + Duration::from_secs(base + hour * 3600);
                for (alias, zone) in [
                    ("US/Eastern", "America/New_York"),
                    ("US/Pacific", "America/Los_Angeles"),
                    ("Canada/Eastern", "America/Toronto"),
                    ("Asia/Calcutta", "Asia/Kolkata"),
                    ("Asia/Katmandu", "Asia/Kathmandu"),
                ] {
                    let want = format_clock_hm_for_tz(at, zone);
                    let got = format_clock_hm_for_tz(at, alias);
                    assert_ne!(want, format_clock_hm_for_tz(at, "UTC"));
                    assert_eq!(got, want, "{at:?}, {alias} vs {zone}");
                }
            }
        }
    }

    #[test]
    fn clock_formats_with_iana_offset_and_dst() {
        // 2026-01-15 12:00:00 UTC（北半球冬季标准时）
        let winter = UNIX_EPOCH + Duration::from_secs(1_768_478_400);
        assert_eq!(format_clock_hm_for_tz(winter, "UTC"), "12:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Asia/Shanghai"), "20:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Asia/Tokyo"), "21:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Asia/Kolkata"), "17:30");
        assert_eq!(format_clock_hm_for_tz(winter, "Asia/Calcutta"), "17:30");
        assert_eq!(format_clock_hm_for_tz(winter, "America/New_York"), "07:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Europe/London"), "12:00");
        assert_eq!(format_clock_hm_for_tz(winter, "Etc/GMT-8"), "20:00");
        assert_eq!(format_clock_hm_for_tz(winter, "UTC+05:30"), "17:30");

        // 2026-07-15 12:00:00 UTC（北半球夏季夏令时）
        let summer = UNIX_EPOCH + Duration::from_secs(1_784_116_800);
        assert_eq!(format_clock_hm_for_tz(summer, "America/New_York"), "08:00");
        assert_eq!(format_clock_hm_for_tz(summer, "US/Eastern"), "08:00");
        assert_eq!(format_clock_hm_for_tz(summer, "Europe/London"), "13:00");
        assert_eq!(format_clock_hm_for_tz(summer, "Asia/Shanghai"), "20:00");
    }

    #[test]
    fn clock_full_formats_date_and_seconds_with_dst() {
        // 2026-01-15 12:00:45 UTC
        let winter = UNIX_EPOCH + Duration::from_secs(1_768_478_445);
        assert_eq!(
            format_clock_full_for_tz(winter, "UTC"),
            "2026-01-15 12:00:45"
        );
        assert_eq!(
            format_clock_full_for_tz(winter, "Asia/Shanghai"),
            "2026-01-15 20:00:45"
        );
        assert_eq!(
            format_clock_full_for_tz(winter, "Asia/Dubai"),
            "2026-01-15 16:00:45"
        );
        assert_eq!(
            format_clock_full_for_tz(winter, "Asia/Calcutta"),
            "2026-01-15 17:30:45"
        );
        assert_eq!(
            format_clock_full_for_tz(winter, "UTC+05:30"),
            "2026-01-15 17:30:45"
        );

        // 2026-07-15 12:00:09 UTC
        let summer = UNIX_EPOCH + Duration::from_secs(1_784_116_809);
        assert_eq!(
            format_clock_full_for_tz(summer, "America/New_York"),
            "2026-07-15 08:00:09"
        );
    }
}
