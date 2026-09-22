//! 通知的存活时长。0 毫秒的自动消失没有意义，构造时就折算成常驻，
//! 渲染层因此只需判断「有没有毫秒数」，不必再处理退化输入。

use std::time::Duration;

/// 一条通知在浏览器里自动消失前的存活时长。`Persistent` 只能由用户点关闭键移除。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationDuration {
    Milliseconds(u64),
    Persistent,
}

impl NotificationDuration {
    /// 未显式声明时长时的默认值。
    pub const DEFAULT_MILLISECONDS: u64 = 5_000;

    pub const fn milliseconds(milliseconds: u64) -> Self {
        if milliseconds == 0 {
            Self::Persistent
        } else {
            Self::Milliseconds(milliseconds)
        }
    }

    pub const fn seconds(seconds: u64) -> Self {
        Self::milliseconds(seconds.saturating_mul(1_000))
    }

    /// 超出 `u64` 毫秒的 `Duration` 饱和到上限而不 panic，时长是展示参数，不值得让请求失败。
    pub fn from_duration(duration: Duration) -> Self {
        Self::milliseconds(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
    }

    /// 自动消失的毫秒数；常驻通知没有。
    pub const fn auto_dismiss_milliseconds(self) -> Option<u64> {
        match self {
            Self::Milliseconds(milliseconds) => Some(milliseconds),
            Self::Persistent => None,
        }
    }

    /// 写进载荷的整数形式，0 表示常驻。
    pub const fn wire(self) -> u64 {
        match self {
            Self::Milliseconds(milliseconds) => milliseconds,
            Self::Persistent => 0,
        }
    }

    pub const fn from_wire(milliseconds: u64) -> Self {
        Self::milliseconds(milliseconds)
    }
}

impl Default for NotificationDuration {
    fn default() -> Self {
        Self::Milliseconds(Self::DEFAULT_MILLISECONDS)
    }
}
