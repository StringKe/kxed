//! 文件上传域槽位：已上传文件列表的外壳、条目、预览、元信息与条目动作。
//! 上传进度条沿用 runtime 自带的 kxed-upload-progress，不在这里重复声明。

use super::kind::ElementKind;

/// 文件列表槽位。列表是 reorder、open、download、preview 与 delete 的共同落点，
/// 没有列表 DOM 时这些能力无处附着，因此它是文件上传字段的主结构而不是装饰。
impl ElementKind {
    pub const FILE_UPLOAD: Self = Self::new("kxed-file-upload");
    pub const FILE_LIST: Self = Self::new("kxed-file-list");
    pub const FILE_LIST_GRID: Self = Self::new("kxed-file-list-grid");
    pub const FILE_LIST_COMPACT: Self = Self::new("kxed-file-list-compact");
    pub const FILE_ITEM: Self = Self::new("kxed-file-item");
    pub const FILE_PREVIEW: Self = Self::new("kxed-file-preview");
    pub const FILE_AVATAR: Self = Self::new("kxed-file-avatar");
    pub const FILE_INFO: Self = Self::new("kxed-file-info");
    pub const FILE_NAME: Self = Self::new("kxed-file-name");
    pub const FILE_META: Self = Self::new("kxed-file-meta");
    pub const FILE_ACTIONS: Self = Self::new("kxed-file-actions");
    pub const FILE_ACTION: Self = Self::new("kxed-file-action");
    pub const FILE_REJECTED: Self = Self::new("kxed-file-rejected");
}
