use crate::task::TriggerError;
use jiff::civil::DateTime;
use jiff::tz::{AmbiguousOffset, TimeZone, TimeZoneDatabase};
use jiff::Timestamp;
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

/// 把 UTC 时刻换成该时区的本地墙钟，供引擎按墙钟枚举。
pub(super) fn wall_clock(zone: &TimeZone, instant: Timestamp) -> Option<DateTime> {
    Some(zone.to_datetime(instant))
}

/// 墙钟时刻落在夏令时跳过的区间里不存在，返回 `None`；回拨重复的时刻取较早的一次。
pub(super) fn instant(zone: &TimeZone, wall: DateTime) -> Option<Timestamp> {
    let ambiguous = zone.to_ambiguous_zoned_datetime(wall);
    if matches!(ambiguous.offset(), AmbiguousOffset::Gap { .. }) {
        return None;
    }
    Some(ambiguous.earlier().ok()?.timestamp())
}
