//! notification：类型化地构造一条富通知，再交给 runtime 层的通知通道投递。schema 层只管
//! 构造面与渲染面；会话存储、每会话上限、跨页扇出与 `$notifications.close` 都归 runtime。

mod builder;
mod duration;
mod payload;
mod render;
mod style;
#[cfg(test)]
mod tests;

pub use builder::{Notification, LEVEL_DANGER, LEVEL_INFO, LEVEL_SUCCESS, LEVEL_WARNING};
pub use duration::NotificationDuration;
pub use render::{notification_renderer, NotificationTheme, DEFAULT_NOTIFICATION_LIMIT};
