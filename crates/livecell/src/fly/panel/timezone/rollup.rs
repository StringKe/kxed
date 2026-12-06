//! 跨时区自然周/自然月 UTC 半开区间与 30 分钟/小时 UTC 桶按目标时区重聚合自然日原语。

use super::calc::{parse_civil_date, start_of_day_utc, UtcRange};
use super::{TimezoneError, ViewerTimezone};
use jiff::civil::Date;
use jiff::{Span, Timestamp};
use std::collections::BTreeMap;

impl ViewerTimezone {
    /// 给定日期 `YYYY-MM-DD` 所属 ISO 自然周（周一 00:00 至下周一 00:00）在当前时区的 UTC 半开区间 `[start, end)`。
    pub fn week_utc_range(&self, date: &str) -> Result<UtcRange, TimezoneError> {
        let d = parse_civil_date(date)?;
        let offset_days = i64::from(d.weekday().to_monday_zero_offset());
        let monday = d
            .checked_sub(Span::new().days(offset_days))
            .map_err(|_| TimezoneError(format!("week start out of range for {date}")))?;
        let next_monday = monday
            .checked_add(Span::new().days(7))
            .map_err(|_| TimezoneError(format!("week end out of range for {date}")))?;
        let tz = self.to_jiff();
        Ok(UtcRange::new(
            start_of_day_utc(&tz, monday)?,
            start_of_day_utc(&tz, next_monday)?,
        ))
    }

    /// 自然月 `(year, month)`（`1..=12`）在当前时区的 UTC 半开区间 `[start, end)`（处理闰年与 DST）。
    pub fn month_utc_range(&self, year: i16, month: i8) -> Result<UtcRange, TimezoneError> {
        let first = Date::new(year, month, 1)
            .map_err(|_| TimezoneError(format!("invalid year-month: {year:04}-{month:02}")))?;
        let (next_year, next_month) = if month == 12 {
            (
                year.checked_add(1)
                    .ok_or_else(|| TimezoneError(format!("year overflow: {year}")))?,
                1,
            )
        } else {
            (year, month + 1)
        };
        let next_first = Date::new(next_year, next_month, 1)
            .map_err(|_| TimezoneError(format!("month end out of range: {year:04}-{month:02}")))?;
        let tz = self.to_jiff();
        Ok(UtcRange::new(
            start_of_day_utc(&tz, first)?,
            start_of_day_utc(&tz, next_first)?,
        ))
    }

    /// 返回给定 UTC 桶起始时间戳（秒）在当前时区归属的自然日 `YYYY-MM-DD`。
    pub fn bucket_local_date(&self, bucket_start_unix_secs: i64) -> Result<String, TimezoneError> {
        let ts = Timestamp::from_second(bucket_start_unix_secs).map_err(|_| {
            TimezoneError(format!(
                "bucket timestamp out of range: {bucket_start_unix_secs}"
            ))
        })?;
        let d = self.to_jiff().to_datetime(ts).date();
        Ok(format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day()))
    }

    /// 枚举当前时区自然日 `date`（`YYYY-MM-DD`）覆盖的全部 UTC 桶起始时间戳（如 `1800` 秒半小时桶或 `3600` 秒小时桶）。
    pub fn day_utc_bucket_starts(
        &self,
        date: &str,
        bucket_secs: i64,
    ) -> Result<Vec<i64>, TimezoneError> {
        if bucket_secs <= 0 || 86_400 % bucket_secs != 0 {
            return Err(TimezoneError(format!(
                "bucket_secs must positively divide 86400, got {bucket_secs}"
            )));
        }
        let range = self.day_utc_range(date)?;
        let start = range.start_unix_secs();
        let end = range.end_unix_secs();
        let first = start.div_euclid(bucket_secs) * bucket_secs;
        let mut cursor = if first < start {
            first + bucket_secs
        } else {
            first
        };
        let mut out = Vec::new();
        while cursor < end {
            out.push(cursor);
            cursor += bucket_secs;
        }
        Ok(out)
    }

    /// 将 30 分钟或小时级 UTC 预聚合桶 `(bucket_start_unix_secs, value)` 按当前时区归属并重聚合为自然日序列。
    pub fn rollup_utc_buckets_by_day<V, F>(
        &self,
        buckets: impl IntoIterator<Item = (i64, V)>,
        mut merge: F,
    ) -> Result<BTreeMap<String, V>, TimezoneError>
    where
        F: FnMut(&mut V, V),
    {
        let mut by_day: BTreeMap<String, V> = BTreeMap::new();
        for (bucket_secs, value) in buckets {
            let day = self.bucket_local_date(bucket_secs)?;
            match by_day.get_mut(&day) {
                Some(existing) => merge(existing, value),
                None => {
                    by_day.insert(day, value);
                }
            }
        }
        Ok(by_day)
    }
}
