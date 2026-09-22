//! 选项类字段槽位：Select、Radio、CheckboxList 与 ToggleButtons 共用的选项文案、
//! 多列栅格、分组标题与紧凑连排。控件外壳槽位仍在 `field` module，这里只收选项本身。

use super::kind::ElementKind;

/// 单个选项的文案结构：有描述时标签与描述竖排，`OPTION_NOWRAP` 关掉换行改成截断。
impl ElementKind {
    pub const OPTION_TEXT: Self = Self::new("kxed-option-text");
    pub const OPTION_LABEL: Self = Self::new("kxed-option-label");
    pub const OPTION_DESCRIPTION: Self = Self::new("kxed-option-description");
    pub const OPTION_NOWRAP: Self = Self::new("kxed-option-nowrap");
    pub const OPTION_STACKED: Self = Self::new("kxed-option-stacked");
}

/// 选项容器：多列栅格复用 `--kxed-cols`，Select 分组与紧凑连排各自成槽。
impl ElementKind {
    pub const OPTIONS_GRID: Self = Self::new("kxed-options-grid");
    pub const SELECT_GROUP: Self = Self::new("kxed-select-group");
    pub const SELECT_GROUP_LABEL: Self = Self::new("kxed-select-group-label");
    pub const TOGGLE_BUTTONS_GROUPED: Self = Self::new("kxed-toggle-buttons-grouped");
    pub const TOGGLE_BUTTON_ICON: Self = Self::new("kxed-toggle-button-icon");
}
