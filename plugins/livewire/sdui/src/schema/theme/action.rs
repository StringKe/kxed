//! 动作域槽位：按钮、链接、动作组下拉与模态框 chrome。

use super::kind::ElementKind;

impl ElementKind {
    pub const BUTTON: Self = Self::new("kxed-button");
    pub const LINK: Self = Self::new("kxed-link");
    pub const PASSWORD_REVEAL: Self = Self::new("kxed-button kxed-button-ghost kxed-button-sm");
}

/// 动作组把多个动作收进一个触发器加面板，避免行内堆一排按钮。
/// icon、badge 与 tooltip 是挂在触发器上的三个装饰位，互不嵌套。
impl ElementKind {
    pub const ACTION_GROUP: Self = Self::new("kxed-action-group");
    pub const ACTION_GROUP_TRIGGER: Self = Self::new("kxed-action-group-trigger");
    pub const ACTION_GROUP_PANEL: Self = Self::new("kxed-action-group-panel");
    pub const ACTION_ICON: Self = Self::new("kxed-action-icon");
    pub const ACTION_BADGE: Self = Self::new("kxed-action-badge");
    pub const ACTION_TOOLTIP: Self = Self::new("kxed-action-tooltip");
}

/// 模态框 chrome：header 与 footer 在滚动区两端固定，close 是 header 右上角的关闭键。
impl ElementKind {
    pub const MODAL_CLOSE: Self = Self::new("kxed-modal-close");
    pub const MODAL_HEADER: Self = Self::new("kxed-modal-header");
    pub const MODAL_FOOTER: Self = Self::new("kxed-modal-footer");
}
