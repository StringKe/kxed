//! `TableQuery` 的日期、UTC 半开日期区间与数值闭区间解析帮助。

use super::values::{FilterValueError, FilterValueErrorKind};
use crate::sdui::table::filter::{next_day_ymd, parse_ymd};

/// 按展示时区日期解析得到的 UTC 半开时间区间 `[start_unix_secs, end_exclusive_unix_secs)`。
/// 任意一端可缺席（如只填起始日期或只填结束日期）；两端均为空时解析返回 `Ok(None)`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UtcDateRange {
    pub from_ymd: Option<String>,
    pub until_ymd: Option<String>,
    pub start_unix_secs: Option<i64>,
    pub end_exclusive_unix_secs: Option<i64>,
    pub start_rfc3339: Option<String>,
    pub end_exclusive_rfc3339: Option<String>,
}

/// 数值闭区间 `[min, max]`；任意一端可缺席，且当两端同时存在时已保证 `min <= max`。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumberRange<T> {
    pub min: Option<T>,
    pub max: Option<T>,
}

impl super::TableQuery {
    /// 读取并校验单日筛选（`YYYY-MM-DD`）。
    pub fn filter_date(&self, key: &str) -> Result<Option<String>, FilterValueError> {
        let Some(text) = self.filter_text(key) else {
            return Ok(None);
        };
        if parse_ymd(&text).is_none() {
            return Err(FilterValueError::new(
                key,
                FilterValueErrorKind::InvalidDate,
            ));
        }
        Ok(Some(text))
    }

    /// 读取 `<key>_from` 与 `<key>_to` 并按当前查看者时区（缺省 UTC）换算为 UTC 半开区间 `[start, end_exclusive)`。
    pub fn filter_date_range(&self, key: &str) -> Result<Option<UtcDateRange>, FilterValueError> {
        let iana = crate::sdui::time::current_viewer_tz_name();
        self.filter_date_range_in_tz(key, iana.as_deref())
    }

    /// 同 [`Self::filter_date_range`]，显式指定 IANA 时区（`None` 表示 UTC）。
    pub fn filter_date_range_in_tz(
        &self,
        key: &str,
        iana_tz: Option<&str>,
    ) -> Result<Option<UtcDateRange>, FilterValueError> {
        let from_key = format!("{key}_from");
        let to_key = format!("{key}_to");
        let from_ymd = self.filter_date(&from_key)?;
        let until_ymd = self.filter_date(&to_key)?;
        if from_ymd.is_none() && until_ymd.is_none() {
            return Ok(None);
        }
        if let (Some(from), Some(until)) = (from_ymd.as_deref(), until_ymd.as_deref()) {
            if from > until {
                return Err(FilterValueError::new(
                    key,
                    FilterValueErrorKind::InvalidRange,
                ));
            }
        }
        let start = from_ymd
            .as_deref()
            .map(|ymd| ymd_midnight_utc(ymd, iana_tz, &from_key))
            .transpose()?;
        let end_exclusive = until_ymd
            .as_deref()
            .map(|ymd| {
                let next = next_day_ymd(ymd).ok_or_else(|| {
                    FilterValueError::new(&to_key, FilterValueErrorKind::InvalidDate)
                })?;
                ymd_midnight_utc(&next, iana_tz, &to_key)
            })
            .transpose()?;
        Ok(Some(UtcDateRange {
            from_ymd,
            until_ymd,
            start_unix_secs: start.as_ref().map(|(s, _)| *s),
            end_exclusive_unix_secs: end_exclusive.as_ref().map(|(s, _)| *s),
            start_rfc3339: start.map(|(_, iso)| iso),
            end_exclusive_rfc3339: end_exclusive.map(|(_, iso)| iso),
        }))
    }

    /// 读取 `<key>_min` 与 `<key>_max` 整数闭区间，校验 `min <= max`。
    pub fn filter_number_range_i64(
        &self,
        key: &str,
    ) -> Result<Option<NumberRange<i64>>, FilterValueError> {
        let min = self.filter_i64(&format!("{key}_min"))?;
        let max = self.filter_i64(&format!("{key}_max"))?;
        if min.is_none() && max.is_none() {
            return Ok(None);
        }
        if let (Some(lo), Some(hi)) = (min, max) {
            if lo > hi {
                return Err(FilterValueError::new(
                    key,
                    FilterValueErrorKind::InvalidRange,
                ));
            }
        }
        Ok(Some(NumberRange { min, max }))
    }

    /// 读取 `<key>_min` 与 `<key>_max` 浮点闭区间，校验 `min <= max`。
    pub fn filter_number_range_f64(
        &self,
        key: &str,
    ) -> Result<Option<NumberRange<f64>>, FilterValueError> {
        let min = self.filter_f64(&format!("{key}_min"))?;
        let max = self.filter_f64(&format!("{key}_max"))?;
        if min.is_none() && max.is_none() {
            return Ok(None);
        }
        if let (Some(lo), Some(hi)) = (min, max) {
            if lo > hi {
                return Err(FilterValueError::new(
                    key,
                    FilterValueErrorKind::InvalidRange,
                ));
            }
        }
        Ok(Some(NumberRange { min, max }))
    }
}

fn ymd_midnight_utc(
    ymd: &str,
    iana_tz: Option<&str>,
    key: &str,
) -> Result<(i64, String), FilterValueError> {
    let tz_name = iana_tz.unwrap_or("UTC");
    let iso = crate::sdui::fields::native::tz::local_date_to_utc_iso(tz_name, ymd)
        .ok_or_else(|| FilterValueError::new(key, FilterValueErrorKind::InvalidDate))?;
    let ts: jiff::Timestamp = iso
        .parse()
        .map_err(|_| FilterValueError::new(key, FilterValueErrorKind::InvalidDate))?;
    Ok((ts.as_second(), iso))
}
