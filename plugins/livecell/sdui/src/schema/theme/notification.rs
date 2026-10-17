//! 通知域槽位：固定定位的容器、两个 live region，以及单条通知的图标、正文与动作区。
//! 外框、data-level 边色与关闭键底色由 runtime 层的 notification.css 提供，
//! 这里只补富通知多出来的结构位，因此换主题不必重写 runtime 已有的那部分。

use super::kind::ElementKind;

impl ElementKind {
    pub const NOTIFICATION_LIST: Self = Self::new("kxed-notifications kxed-notification-stack");
    pub const NOTIFICATION_REGION: Self = Self::new("kxed-notification-region");
    pub const NOTIFICATION: Self = Self::new("kxed-notification kxed-notification-themed");
    pub const NOTIFICATION_MAIN: Self = Self::new("kxed-notification-main");
    pub const NOTIFICATION_ICON: Self = Self::new("kxed-notification-icon");
    pub const NOTIFICATION_CONTENT: Self = Self::new("kxed-notification-content");
    pub const NOTIFICATION_TITLE: Self = Self::new("kxed-notification-title");
    pub const NOTIFICATION_BODY: Self = Self::new("kxed-notification-body");
    pub const NOTIFICATION_ACTIONS: Self = Self::new("kxed-notification-actions");
    pub const NOTIFICATION_CLOSE: Self = Self::new("kxed-notification-close kxed-close-button");
}
