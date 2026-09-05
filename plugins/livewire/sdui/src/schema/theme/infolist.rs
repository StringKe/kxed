//! Infolist 只读详情槽位：chrome 是 `<dl>` 语义，label 在值上方，不复用表单字段外壳。

use super::kind::ElementKind;

impl ElementKind {
    pub const INFOLIST: Self = Self::new("kxed-infolist");
    pub const INFOLIST_ENTRY: Self = Self::new("kxed-infolist-entry");
    pub const INFOLIST_ENTRY_LABEL: Self = Self::new("kxed-infolist-entry-label");
    pub const INFOLIST_ENTRY_VALUE: Self = Self::new("kxed-infolist-entry-value");
    pub const INFOLIST_ENTRY_HELPER: Self = Self::new("kxed-infolist-entry-helper");
    pub const INFOLIST_PLACEHOLDER: Self = Self::new("kxed-infolist-placeholder");
    pub const INFOLIST_BADGE: Self = Self::new("kxed-infolist-badge");
    pub const INFOLIST_ICON: Self = Self::new("kxed-infolist-icon");
    pub const INFOLIST_IMAGE: Self = Self::new("kxed-infolist-image");
    pub const INFOLIST_COLOR: Self = Self::new("kxed-infolist-color");
    pub const INFOLIST_LIST: Self = Self::new("kxed-infolist-list");
    pub const INFOLIST_COPY: Self = Self::new("kxed-infolist-copy");
    pub const INFOLIST_REPEATABLE: Self = Self::new("kxed-infolist-repeatable");
    pub const INFOLIST_REPEATABLE_ITEM: Self = Self::new("kxed-infolist-repeatable-item");
}

/// Infolist 扩展槽位：条目级的 tooltip 与图标、左右分栏、键值对表、
/// 布尔与 URL 的专用呈现，以及等宽代码块。
impl ElementKind {
    pub const INFOLIST_ENTRY_TOOLTIP: Self = Self::new("kxed-infolist-entry-tooltip");
    pub const INFOLIST_ENTRY_ICON: Self = Self::new("kxed-infolist-entry-icon");
    pub const INFOLIST_SPLIT: Self = Self::new("kxed-infolist-split");
    pub const INFOLIST_KEY_VALUES: Self = Self::new("kxed-infolist-key-values");
    pub const INFOLIST_BOOLEAN: Self = Self::new("kxed-infolist-boolean");
    pub const INFOLIST_URL: Self = Self::new("kxed-infolist-url");
    pub const INFOLIST_CODE: Self = Self::new("kxed-infolist-code");
}
