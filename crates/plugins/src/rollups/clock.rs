//! UTC 日期、微秒时间戳、刻度对齐与可注入时钟；时间分桶与日边界计算直接复用 `kxed_utils::time`。

use crate::rollups::RollupError;
use kxed_utils::time::{floor_bucket_secs, start_of_utc_day_secs, SECONDS_PER_DAY};
use sea_orm::prelude::DateTimeUtc;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime};

/// 不可变的 UTC 自然日（`YYYY-MM-DD`），用于按天重算、回填、重扫与切片日期过滤。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct UtcDay(Date);

impl UtcDay {
    /// 按公历年月日构造 UTC 日期。
    pub fn from_ymd(year: i32, month: u8, day: u8) -> Result<Self, RollupError> {
        let month = Month::try_from(month)
            .map_err(|_| RollupError::invalid(format!("invalid month `{month}`")))?;
        let date = Date::from_calendar_date(year, month, day)
            .map_err(|error| RollupError::invalid(format!("invalid UTC date: {error}")))?;
        Ok(Self(date))
    }

    /// 由 `DateTimeUtc` 提取所属 UTC 自然日。
    pub fn from_datetime(at: DateTimeUtc) -> Self {
        let day_start = start_of_utc_day_secs(at.unix_timestamp());
        let dt =
            OffsetDateTime::from_unix_timestamp(day_start).unwrap_or(OffsetDateTime::UNIX_EPOCH);
        Self(dt.date())
    }

    /// 由 Unix 秒提取所属 UTC 自然日。
    pub fn from_unix_secs(unix_secs: i64) -> Self {
        let day_start = start_of_utc_day_secs(unix_secs);
        let dt =
            OffsetDateTime::from_unix_timestamp(day_start).unwrap_or(OffsetDateTime::UNIX_EPOCH);
        Self(dt.date())
    }

    /// 返回当天 UTC 00:00:00。
    pub fn start_datetime(self) -> DateTimeUtc {
        DateTimeUtc(self.0.midnight().assume_utc())
    }

    /// 返回次日 UTC 00:00:00（左闭右开区间上界）。
    pub fn next_day_start_datetime(self) -> DateTimeUtc {
        self.next_day()
            .map(Self::start_datetime)
            .unwrap_or_else(|| self.start_datetime())
    }

    /// 返回当天 `[start, end)` 的 UTC 微秒区间。
    pub fn range_micros(self) -> (i64, i64) {
        let start = datetime_to_micros(self.start_datetime());
        let end = start.saturating_add(SECONDS_PER_DAY * 1_000_000);
        (start, end)
    }

    /// 前一日。
    pub fn prev_day(self) -> Option<Self> {
        self.0.previous_day().map(Self)
    }

    /// 次日。
    pub fn next_day(self) -> Option<Self> {
        self.0.next_day().map(Self)
    }

    /// 向前偏移 `days` 天。
    pub fn sub_days(self, days: u32) -> Self {
        let mut current = self;
        for _ in 0..days {
            match current.prev_day() {
                Some(prev) => current = prev,
                None => break,
            }
        }
        current
    }

    /// 从近到远（含两端）枚举 `from..=to` 的全部 UTC 日。
    pub fn iter_descending(from: Self, to: Self) -> Vec<Self> {
        if from > to {
            return Vec::new();
        }
        let mut days = Vec::new();
        let mut cursor = to;
        while cursor >= from {
            days.push(cursor);
            match cursor.prev_day() {
                Some(prev) if prev < cursor => cursor = prev,
                _ => break,
            }
        }
        days
    }

    /// 从早到晚（含两端）枚举 `from..=to` 的全部 UTC 日。
    pub fn iter_ascending(from: Self, to: Self) -> Vec<Self> {
        let mut days = Self::iter_descending(from, to);
        days.reverse();
        days
    }

    pub fn date(self) -> Date {
        self.0
    }
}

impl fmt::Display for UtcDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}",
            self.0.year(),
            u8::from(self.0.month()),
            self.0.day()
        )
    }
}

impl fmt::Debug for UtcDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for UtcDay {
    type Err = RollupError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let trimmed = text.trim();
        let mut parts = trimmed.split('-');
        let (Some(y), Some(m), Some(d), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(RollupError::invalid(format!(
                "expected YYYY-MM-DD UTC date, got `{trimmed}`"
            )));
        };
        let year: i32 = y
            .parse()
            .map_err(|_| RollupError::invalid(format!("invalid year in `{trimmed}`")))?;
        let month: u8 = m
            .parse()
            .map_err(|_| RollupError::invalid(format!("invalid month in `{trimmed}`")))?;
        let day: u8 = d
            .parse()
            .map_err(|_| RollupError::invalid(format!("invalid day in `{trimmed}`")))?;
        Self::from_ymd(year, month, day)
    }
}

impl TryFrom<String> for UtcDay {
    type Error = RollupError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<UtcDay> for String {
    fn from(day: UtcDay) -> Self {
        day.to_string()
    }
}

/// 由 `#[derive(RollupSlice)]` 在标注了 `#[rollup(day)]` 的字段上自动调用，提取所属 UTC 自然日。
pub trait RollupDayValue {
    fn to_utc_day(&self) -> Option<UtcDay>;
}

impl RollupDayValue for UtcDay {
    fn to_utc_day(&self) -> Option<UtcDay> {
        Some(*self)
    }
}

impl RollupDayValue for Date {
    fn to_utc_day(&self) -> Option<UtcDay> {
        Some(UtcDay(*self))
    }
}

impl RollupDayValue for DateTimeUtc {
    fn to_utc_day(&self) -> Option<UtcDay> {
        Some(UtcDay::from_datetime(*self))
    }
}

impl RollupDayValue for OffsetDateTime {
    fn to_utc_day(&self) -> Option<UtcDay> {
        Some(UtcDay::from_datetime(DateTimeUtc(*self)))
    }
}

impl RollupDayValue for PrimitiveDateTime {
    fn to_utc_day(&self) -> Option<UtcDay> {
        Some(UtcDay(self.date()))
    }
}

impl RollupDayValue for i64 {
    fn to_utc_day(&self) -> Option<UtcDay> {
        Some(UtcDay::from_unix_secs(*self))
    }
}

impl RollupDayValue for String {
    fn to_utc_day(&self) -> Option<UtcDay> {
        if let Ok(day) = self.parse::<UtcDay>() {
            return Some(day);
        }
        kxed_utils::time::parse_rfc3339_lenient(self)
            .ok()
            .and_then(|st| st.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .map(UtcDay::from_unix_secs)
    }
}

impl<T: RollupDayValue> RollupDayValue for Option<T> {
    fn to_utc_day(&self) -> Option<UtcDay> {
        self.as_ref().and_then(RollupDayValue::to_utc_day)
    }
}

/// 引擎时钟接口；生产默认读本机/数据库物理时钟，测试可注入可控时钟。
pub trait RollupClock: Send + Sync + 'static {
    fn now(&self) -> DateTimeUtc;
}

/// 基于系统时钟截断到微秒的默认 UTC 时钟。
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemRollupClock;

impl RollupClock for SystemRollupClock {
    fn now(&self) -> DateTimeUtc {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let micros = i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX);
        micros_to_datetime(micros)
    }
}

pub type SharedRollupClock = Arc<dyn RollupClock>;

/// `DateTimeUtc` 转 UTC 微秒时间戳。
pub fn datetime_to_micros(at: DateTimeUtc) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000).unwrap_or(i64::MAX)
}

/// UTC 微秒时间戳还原为 `DateTimeUtc`。
pub fn micros_to_datetime(micros: i64) -> DateTimeUtc {
    DateTimeUtc(
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros) * 1_000)
            .unwrap_or(OffsetDateTime::UNIX_EPOCH),
    )
}

/// 在 `DateTimeUtc` 上正向偏移一段标准 `Duration`。
pub fn add_duration(at: DateTimeUtc, duration: Duration) -> DateTimeUtc {
    let delta = time::Duration::try_from(duration).unwrap_or(time::Duration::ZERO);
    DateTimeUtc(at.0 + delta)
}

/// 在 `DateTimeUtc` 上回退一段标准 `Duration`。
pub fn sub_duration(at: DateTimeUtc, duration: Duration) -> DateTimeUtc {
    let delta = time::Duration::try_from(duration).unwrap_or(time::Duration::ZERO);
    DateTimeUtc(at.0 - delta)
}

/// 计算两个 `DateTimeUtc` 之间的整秒差（`later - earlier`）。
pub fn elapsed_secs(later: DateTimeUtc, earlier: DateTimeUtc) -> i64 {
    (later.0 - earlier.0).whole_seconds()
}

/// 将时刻向下对齐到 `tick_interval` 整数倍刻度（复用 `kxed_utils::time::floor_bucket_secs`）。
pub fn floor_tick(at: DateTimeUtc, tick_interval: Duration) -> DateTimeUtc {
    let secs = at.unix_timestamp();
    let aligned = floor_bucket_secs(secs, tick_interval).unwrap_or(secs);
    DateTimeUtc(OffsetDateTime::from_unix_timestamp(aligned).unwrap_or(at.0))
}

/// 向上取严格晚于 `at` 的下一个刻度边界。
pub fn next_tick_after(at: DateTimeUtc, tick_interval: Duration) -> DateTimeUtc {
    let step = i64::try_from(tick_interval.as_secs().max(1)).unwrap_or(1);
    let floored = floor_tick(at, tick_interval);
    DateTimeUtc(
        OffsetDateTime::from_unix_timestamp(floored.unix_timestamp().saturating_add(step))
            .unwrap_or(at.0),
    )
}

/// 格式化为 SQL `YYYY-MM-DD HH:MM:SS.ffffff`（TiDB `AS OF TIMESTAMP` 使用）。
pub fn format_sql_timestamp(at: DateTimeUtc) -> String {
    let utc = at.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:06}",
        utc.year(),
        u8::from(utc.month()),
        utc.day(),
        utc.hour(),
        utc.minute(),
        utc.second(),
        utc.microsecond(),
    )
}
