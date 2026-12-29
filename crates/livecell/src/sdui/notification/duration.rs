//! 通知的存活时长。零时长的自动消失没有意义，构造时就折算成常驻，渲染层因此只需判断「有没有自动消失时长」，不必再处理退化输入。

use std::time::Duration;

/// 一条通知在浏览器里自动消失前的存活时长。`Persistent` 只能由用户点关闭键移除。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationDuration {
    After(Duration),
    Persistent,
}

impl NotificationDuration {
    /// 未显式声明时长时的默认值，也是通知在页面上停留的下限。
    pub const DEFAULT: Duration = Duration::from_secs(5);

    /// 零时长折算成常驻；wire 上按整数毫秒传，不足 1 毫秒的部分舍去。
    pub const fn after(duration: Duration) -> Self {
        if duration.as_millis() == 0 {
            Self::Persistent
        } else {
            Self::After(duration)
        }
    }

    /// 自动消失前的时长；常驻通知没有。
    pub const fn auto_dismiss(self) -> Option<Duration> {
        match self {
            Self::After(duration) => Some(duration),
            Self::Persistent => None,
        }
    }

    /// 写进载荷的整数毫秒，0 表示常驻；超出 `u64` 的时长饱和到上限，时长是展示参数，不值得让请求失败。
    pub fn wire(self) -> u64 {
        match self {
            Self::After(duration) => u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
            Self::Persistent => 0,
        }
    }

    pub const fn from_wire(milliseconds: u64) -> Self {
        Self::after(Duration::from_millis(milliseconds))
    }
}

impl Default for NotificationDuration {
    fn default() -> Self {
        Self::After(Self::DEFAULT)
    }
}

impl From<Duration> for NotificationDuration {
    fn from(duration: Duration) -> Self {
        Self::after(duration)
    }
}
