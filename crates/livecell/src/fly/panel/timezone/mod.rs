//! `ViewerTimezone` 业务展示时区上下文与 Cookie 编解码。

mod switcher;

pub use switcher::{MemoryTimezoneStore, TimezoneStore, TimezoneSwitcher};

use super::defaults::PanelDefaults;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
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

const COOKIE_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

tokio::task_local! {
    static TASK_TIMEZONE: ViewerTimezone;
}

thread_local! {
    static SYNC_TIMEZONE: RefCell<Option<ViewerTimezone>> = const { RefCell::new(None) };
}

/// 非法 IANA 时区标识错误。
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
    pub fn new(iana: impl Into<String>) -> Result<Self, TimezoneError> {
        let raw = iana.into();
        let trimmed = raw.trim();
        if !is_valid_iana(trimmed) {
            return Err(TimezoneError(raw));
        }
        Ok(Self {
            iana: trimmed.to_owned(),
        })
    }

    pub fn utc() -> Self {
        Self {
            iana: "UTC".to_owned(),
        }
    }

    /// 读取当前页面上下文中的 `ViewerTimezone`；未显式设置时回退到 `PanelDefaults::timezone`，最终回退 `UTC`。
    pub fn current() -> Self {
        if let Some(tz) = SYNC_TIMEZONE.with(|slot| slot.borrow().clone()) {
            return tz;
        }
        if let Ok(tz) = TASK_TIMEZONE.try_with(Clone::clone) {
            return tz;
        }
        Self::new(PanelDefaults::current().current_timezone()).unwrap_or_else(|_| Self::utc())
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
                let decoded = percent_decode_str(v.trim()).decode_utf8().ok()?;
                return Self::new(decoded.as_ref()).ok();
            }
        }
        None
    }

    pub fn set_cookie_header(&self) -> String {
        self.set_cookie_header_named(TIMEZONE_COOKIE)
    }

    pub fn set_cookie_header_named(&self, name: &str) -> String {
        let encoded = utf8_percent_encode(&self.iana, COOKIE_VALUE);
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

fn is_valid_iana(value: &str) -> bool {
    if value.is_empty() || value.len() > 64 || value.contains("..") {
        return false;
    }
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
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
