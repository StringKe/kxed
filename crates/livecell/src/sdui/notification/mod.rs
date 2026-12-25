//! notification：类型化地构造一条富通知，再交给 runtime 层的通知通道投递。schema 层只管构造面与渲染面；会话存储、每会话上限、跨页扇出与 `$notifications.close` 都归 runtime。

mod builder;
mod duration;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz;
mod payload;
#[cfg(test)]
mod payload_tests;
mod position;
mod render;
#[cfg(test)]
mod render_tests;
mod style;
#[cfg(test)]
mod tests;

pub use builder::{LEVEL_DANGER, LEVEL_INFO, LEVEL_SUCCESS, LEVEL_WARNING, Notification};
pub use duration::NotificationDuration;
#[doc(hidden)]
pub use payload::{reseal_peer_html, strip_unsealed_html};
pub use position::NotificationPosition;
pub use render::{DEFAULT_NOTIFICATION_LIMIT, NotificationTheme, notification_renderer};
