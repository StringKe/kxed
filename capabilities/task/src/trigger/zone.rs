use crate::TriggerError;
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use jiff::tz::{AmbiguousOffset, TimeZone, TimeZoneDatabase};
use std::sync::{Arc, LazyLock};

pub(super) const PREFIX: &str = "CRON_TZ=";

// 固定用随 binary 打包的 tzdb：同一 binary 的所有进程算出相同的 occurrence，不受各机器系统 zoneinfo 版本影响。
static DATABASE: LazyLock<TimeZoneDatabase> = LazyLock::new(TimeZoneDatabase::bundled);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CronZone {
    name: Arc<str>,
    zone: TimeZone,
}

impl CronZone {
    fn lookup(name: &str) -> Result<Self, TriggerError> {
        let zone = DATABASE.get(name).map_err(|_| {
            TriggerError::CronSyntax(format!(
                "unknown Cron time zone `{name}`: use an IANA name such as `Asia/Shanghai` or `America/New_York`"
            ))
        })?;
        let name = Arc::from(zone.iana_name().unwrap_or(name));
        Ok(Self { name, zone })
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn time_zone(&self) -> &TimeZone {
        &self.zone
    }
}

/// 拆出首个 `CRON_TZ=<IANA 名>` token，返回时区与其后表达式在原文中的起始字节。
pub(super) fn split(source: &str) -> Result<(Option<CronZone>, usize), TriggerError> {
    let trimmed = source.trim_start();
    let Some(rest) = trimmed.strip_prefix(PREFIX) else {
        if trimmed.starts_with("TZ=") {
            return Err(TriggerError::CronSyntax(format!(
                "Cron time zone prefix is `{PREFIX}<IANA name>`, not `TZ=`"
            )));
        }
        return Ok((None, 0));
    };
    let name = rest.split(char::is_whitespace).next().unwrap_or_default();
    let zone = CronZone::lookup(name)?;
    let after_name = &rest[name.len()..];
    let body = source.len() - after_name.trim_start().len();
    Ok((Some(zone), body))
}

/// 把 UTC 时刻换成该时区的本地墙钟，借 `DateTime<Utc>` 承载：UTC 没有跳变，cron 按它枚举的每个墙钟时刻恰好出现一次。
pub(super) fn wall_clock(zone: &TimeZone, instant: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let nanos = i32::try_from(instant.timestamp_subsec_nanos()).ok()?;
    let timestamp = jiff::Timestamp::new(instant.timestamp(), nanos).ok()?;
    let local = zone.to_datetime(timestamp);
    let date = NaiveDate::from_ymd_opt(
        local.year().into(),
        u32::try_from(local.month()).ok()?,
        u32::try_from(local.day()).ok()?,
    )?;
    let time = date.and_hms_nano_opt(
        u32::try_from(local.hour()).ok()?,
        u32::try_from(local.minute()).ok()?,
        u32::try_from(local.second()).ok()?,
        u32::try_from(local.subsec_nanosecond()).ok()?,
    )?;
    Some(time.and_utc())
}

/// 墙钟时刻落在夏令时跳过的区间里不存在，返回 `None`；回拨重复的时刻取较早的一次。
pub(super) fn instant(zone: &TimeZone, wall: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let local = jiff::civil::DateTime::new(
        i16::try_from(wall.year()).ok()?,
        i8::try_from(wall.month()).ok()?,
        i8::try_from(wall.day()).ok()?,
        i8::try_from(wall.hour()).ok()?,
        i8::try_from(wall.minute()).ok()?,
        i8::try_from(wall.second()).ok()?,
        0,
    )
    .ok()?;
    let ambiguous = zone.to_ambiguous_timestamp(local);
    if matches!(ambiguous.offset(), AmbiguousOffset::Gap { .. }) {
        return None;
    }
    let timestamp = ambiguous.earlier().ok()?;
    DateTime::from_timestamp(
        timestamp.as_second(),
        u32::try_from(timestamp.subsec_nanosecond()).ok()?,
    )
}
