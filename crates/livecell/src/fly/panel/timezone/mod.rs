//! `ViewerTimezone` 业务展示时区上下文与 Cookie 编解码。

mod alias;
mod calc;
#[cfg(test)]
mod calc_tests;
mod config;
mod rollup;
mod switcher;

pub use calc::UtcRange;
pub use config::TimezoneConfig;
pub use switcher::{MemoryTimezoneStore, TimezoneStore, TimezoneSwitcher};

use super::defaults::PanelDefaults;
use kxed_utils::codec::{decode_url_component, encode_url_component};
use std::cell::RefCell;
use std::fmt;
use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

/// 业务时区偏好默认 Cookie 名称。
pub const TIMEZONE_COOKIE: &str = "kxed_tz";

/// 业务时区偏好 Cookie 有效期（1 年）。
pub const TIMEZONE_COOKIE_MAX_AGE: u64 = 60 * 60 * 24 * 365;

/// 顶栏时区切换器触发的 Livecell 动作名。
pub const ACTION_SET_TIMEZONE: &str = "$panel.set_timezone";

tokio::task_local! {
    static TASK_TIMEZONE: ViewerTimezone;
}

thread_local! {
    static SYNC_TIMEZONE: RefCell<Option<ViewerTimezone>> = const { RefCell::new(None) };
}

/// 时区标识或换算入参（日期及其先后顺序、时刻、格式串、桶宽）非法，或时刻超出范围。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimezoneError(pub String);

impl fmt::Display for TimezoneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid timezone identifier: {}", self.0)
    }
}

impl std::error::Error for TimezoneError {}

/// 统一业务展示时区类型，供时间列、日期筛选与仪表盘卡片读取。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ViewerTimezone {
    iana: String,
}

impl ViewerTimezone {
    /// 归一化浏览器旧 IANA 别名并校验内置 tzdb 合法性。
    pub fn normalize_iana(iana: &str) -> Result<String, TimezoneError> {
        alias::normalize_iana(iana).map(|(canonical, _)| canonical)
    }

    pub fn new(iana: impl Into<String>) -> Result<Self, TimezoneError> {
        let raw = iana.into();
        let canonical = Self::normalize_iana(&raw)?;
        Ok(Self { iana: canonical })
    }

    pub fn utc() -> Self {
        Self {
            iana: "UTC".to_owned(),
        }
    }

    /// 读取当前页面上下文中的 `ViewerTimezone`；未显式设置时回退到 `PanelDefaults::timezone`，最终回退 `UTC`。
    pub fn current() -> Self {
        Self::scoped().unwrap_or_else(|| {
            Self::new(PanelDefaults::current().current_timezone()).unwrap_or_else(|_| Self::utc())
        })
    }

    /// 按内置表格导出的约定从下载请求的查询串取时区：读 `tz`，缺省或非法时回退 [`Self::current`]。
    pub fn from_query(query: Option<&str>) -> Self {
        query
            .and_then(|query| {
                query
                    .trim_start_matches('?')
                    .split('&')
                    .filter_map(|pair| pair.split_once('='))
                    .filter(|(key, _)| *key == "tz")
                    .map(|(_, value)| value)
                    .next_back()
            })
            // 只做百分号解码：`Etc/GMT+3` 里的 `+` 不能当成空格。
            .and_then(|raw| percent_encoding::percent_decode_str(raw).decode_utf8().ok())
            .and_then(|decoded| Self::new(decoded.as_ref()).ok())
            .unwrap_or_else(Self::current)
    }

    /// 在这个时区下执行 `future`，期间 [`Self::current`]、日期范围筛选与时间格式化都按它计算。
    /// 只覆盖 `future` 本身：它返回的流和另行 spawn 的任务读不到。
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        scope_async(self, future).await
    }

    /// 面板之外的时间展示须留给浏览器换算，不能把服务端的 UTC 回退误作业务设置。
    pub(crate) fn scoped() -> Option<Self> {
        SYNC_TIMEZONE
            .with(|slot| slot.borrow().clone())
            .or_else(|| TASK_TIMEZONE.try_with(Clone::clone).ok())
    }

    pub fn as_str(&self) -> &str {
        &self.iana
    }

    pub fn from_cookie_header(cookie_header: &str) -> Option<Self> {
        Self::from_cookie_named(cookie_header, TIMEZONE_COOKIE)
    }

    pub fn from_cookie_named(cookie_header: &str, name: &str) -> Option<Self> {
        for part in cookie_header.split(';') {
            let Some((k, v)) = part.trim().split_once('=') else {
                continue;
            };
            if k.trim() == name {
                let decoded = decode_url_component(v.trim()).ok()?;
                return Self::new(decoded).ok();
            }
        }
        None
    }

    pub fn set_cookie_header(&self) -> String {
        self.set_cookie_header_named(TIMEZONE_COOKIE)
    }

    pub fn set_cookie_header_named(&self, name: &str) -> String {
        let encoded = encode_url_component(&self.iana);
        format!("{name}={encoded}; Path=/; Max-Age={TIMEZONE_COOKIE_MAX_AGE}; SameSite=Lax")
    }

    /// 将 `SystemTime` 按 UTC `HH:MM` 输出初始时钟文本（浏览器端可按 `data-timezone` 实时刷新）。
    pub fn format_clock_hm(time: SystemTime) -> String {
        let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) % 86_400;
        let hours = secs / 3600;
        let minutes = (secs % 3600) / 60;
        format!("{hours:02}:{minutes:02}")
    }
}

impl Default for ViewerTimezone {
    fn default() -> Self {
        Self::utc()
    }
}

impl fmt::Display for ViewerTimezone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.iana)
    }
}

pub(crate) async fn scope_async<F, R>(timezone: ViewerTimezone, future: F) -> R
where
    F: Future<Output = R>,
{
    TASK_TIMEZONE.scope(timezone, future).await
}

pub(crate) fn scope_sync<R>(timezone: &ViewerTimezone, f: impl FnOnce() -> R) -> R {
    SYNC_TIMEZONE.with(|slot| {
        let prev = slot.borrow_mut().replace(timezone.clone());
        struct Guard(Option<ViewerTimezone>);
        impl Drop for Guard {
            fn drop(&mut self) {
                SYNC_TIMEZONE.with(|slot| *slot.borrow_mut() = self.0.take());
            }
        }
        let _guard = Guard(prev);
        f()
    })
}

#[cfg(test)]
mod roundtrip_proptest {
    use super::ViewerTimezone;
    use jiff::Timestamp;
    use proptest::prelude::*;

    const ZONES: &[&str] = &[
        "UTC",
        "Asia/Shanghai",
        "Asia/Kolkata",
        "Asia/Kathmandu",
        "America/New_York",
        "America/Los_Angeles",
        "America/Sao_Paulo",
        "America/Havana",
        "Europe/London",
        "Australia/Sydney",
    ];

    /// 已知 DST 春跳（Gap）与秋回（Fold）窗口：`(iana, date, hour)`。
    const DST_WINDOWS: &[(&str, &str, u8)] = &[
        ("America/New_York", "2026-03-08", 2),
        ("America/New_York", "2026-11-01", 1),
        ("Europe/London", "2026-03-29", 1),
        ("Europe/London", "2026-10-25", 1),
        ("Australia/Sydney", "2026-10-04", 2),
        ("Australia/Sydney", "2026-04-05", 2),
        ("America/Sao_Paulo", "2018-11-04", 0),
        ("America/Havana", "2024-03-10", 0),
        ("America/Havana", "2024-11-03", 0),
    ];

    proptest! {
        #[test]
        fn utc_local_utc_round_trip_is_idempotent_across_timezones(
            zone_idx in 0usize..ZONES.len(),
            unix_secs in 1_577_836_800i64..1_924_992_000i64,
        ) {
            let tz = ViewerTimezone::new(ZONES[zone_idx]).unwrap();
            let utc_iso = Timestamp::from_second(unix_secs).unwrap().to_string();
            let local_1 = tz.utc_iso_to_local_datetime(&utc_iso, true).unwrap();
            let utc_1 = tz.local_datetime_to_utc_iso(&local_1).unwrap();
            let local_2 = tz.utc_iso_to_local_datetime(&utc_1, true).unwrap();
            let utc_2 = tz.local_datetime_to_utc_iso(&local_2).unwrap();

            // 经一次规范化（处理秋回歧义）后，后续本地<->UTC 往返严格幂等
            prop_assert_eq!(local_1, local_2);
            prop_assert_eq!(utc_1, utc_2);
            // 传入已带 Z 的 UTC 时刻自身保持幂等
            prop_assert_eq!(tz.local_datetime_to_utc_iso(&utc_iso).unwrap(), utc_iso);
        }

        #[test]
        fn dst_gap_and_fold_local_to_utc_is_strictly_idempotent(
            window_idx in 0usize..DST_WINDOWS.len(),
            minute in 0u8..60u8,
            second in 0u8..60u8,
        ) {
            let (iana, date, hour) = DST_WINDOWS[window_idx];
            let tz = ViewerTimezone::new(iana).unwrap();
            let raw_local = format!("{date}T{hour:02}:{minute:02}:{second:02}");

            let utc_1 = tz.local_datetime_to_utc_iso(&raw_local).unwrap();
            let normalized_local = tz.utc_iso_to_local_datetime(&utc_1, true).unwrap();
            let utc_2 = tz.local_datetime_to_utc_iso(&normalized_local).unwrap();
            let normalized_local_2 = tz.utc_iso_to_local_datetime(&utc_2, true).unwrap();

            prop_assert_eq!(utc_1, utc_2);
            prop_assert_eq!(normalized_local, normalized_local_2);
        }
    }
}
