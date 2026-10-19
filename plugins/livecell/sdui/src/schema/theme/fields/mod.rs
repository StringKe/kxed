//! 字段域槽位：外壳、内容槽、输入控件与选项控件。

mod choice;
mod collection;
mod datetime;
mod editor;
mod file_upload;

use super::kind::ElementKind;

/// 字段外壳与输入控件槽位：与仓库内 CSS 的 kxed-* class 一一对应。
impl ElementKind {
    pub const FIELD: Self = Self::new("kxed-field");
    pub const FIELD_HEADER: Self = Self::new("kxed-field-header");
    pub const LABEL: Self = Self::new("kxed-label");
    /// label 与字段说明标记并排的一组；只在字段声明了 `tooltip` 时出现。
    pub const FIELD_TITLE: Self = Self::new("kxed-field-title");
    /// 字段说明的问号标记，悬停或聚焦时由外层 SDUI Tooltip 给出说明。
    pub const FIELD_TOOLTIP: Self = Self::new("kxed-field-tooltip");
    pub const HINT: Self = Self::new("kxed-hint");
    pub const HELPER: Self = Self::new("kxed-helper");
    pub const ERROR: Self = Self::new("kxed-error");
    pub const REQUIRED: Self = Self::new("kxed-required");
    pub const INPUT_WRAP: Self = Self::new("kxed-input-wrap");
    pub const AFFIX: Self = Self::new("kxed-affix");
    pub const INPUT: Self = Self::new("kxed-input");
    pub const TEXT_INPUT: Self = Self::input_control("kxed-text-input");
    pub const TEXTAREA: Self = Self::input_control("kxed-textarea");
    pub const SELECT: Self = Self::input_control("kxed-select");
    pub const SELECT_PANEL: Self = Self::new("kxed-select-panel");
    pub const SELECT_LIST: Self = Self::new("kxed-select-list");
    pub const SELECT_OPTION: Self = Self::new("kxed-select-option");
    pub const SELECT_STATUS: Self = Self::new("kxed-select-status");
    pub const SELECT_MORE: Self = Self::new("kxed-select-more");
    pub const CHECKBOX: Self = Self::new("kxed-checkbox");
    pub const CHECKBOX_FIELD: Self = Self::new("kxed-checkbox-field");
    pub const CHECKBOX_LIST: Self = Self::new("kxed-checkbox-list");
    pub const OPTIONS_INLINE: Self = Self::new("kxed-options-inline");
    pub const OPTIONS_SEARCH: Self = Self::new("kxed-options-search");
    pub const RADIO: Self = Self::new("kxed-radio");
    pub const RADIO_GROUP: Self = Self::new("kxed-radio-group");
    pub const TOGGLE: Self = Self::new("kxed-toggle");
    pub const TOGGLE_FIELD: Self = Self::new("kxed-toggle-field");
    pub const COLOR_INPUT: Self = Self::input_control("kxed-color-input");
    pub const PLACEHOLDER: Self = Self::new("kxed-placeholder");
    pub const SLIDER: Self = Self::new("kxed-slider");
    pub const TAGS_INPUT: Self = Self::new("kxed-tags-input");
    pub const TAG: Self = Self::new("kxed-tag");
    pub const TAG_CLOSE: Self = Self::new("kxed-tag-close");
    pub const KEY_VALUE: Self = Self::new("kxed-key-value");
    pub const KEY_VALUE_ROW: Self = Self::new("kxed-key-value-row");
    pub const KEY_VALUE_ADD: Self = Self::new("kxed-key-value-add");
    pub const KEY_VALUE_DELETE: Self = Self::new("kxed-key-value-delete");
    pub const TOGGLE_BUTTONS: Self = Self::new("kxed-toggle-buttons");
    pub const TOGGLE_BUTTON: Self = Self::new("kxed-toggle-button");
}

/// 字段内容槽：label 与控件各有前后上下四个插入点，组件不必为每种装饰新增 chrome 字段。
/// above/below 在块流方向另起一行，before/after 在行内方向与目标并排。
impl ElementKind {
    pub const SLOT_ABOVE_LABEL: Self = Self::new("kxed-slot-above-label");
    pub const SLOT_BEFORE_LABEL: Self = Self::new("kxed-slot-before-label");
    pub const SLOT_AFTER_LABEL: Self = Self::new("kxed-slot-after-label");
    pub const SLOT_BELOW_LABEL: Self = Self::new("kxed-slot-below-label");
    pub const SLOT_ABOVE_CONTENT: Self = Self::new("kxed-slot-above-content");
    pub const SLOT_BEFORE_CONTENT: Self = Self::new("kxed-slot-before-content");
    pub const SLOT_AFTER_CONTENT: Self = Self::new("kxed-slot-after-content");
    pub const SLOT_BELOW_CONTENT: Self = Self::new("kxed-slot-below-content");
}

/// 字段补充槽位：多个控件熔接成一个视觉整体、开关两端文案、左右分栏、
/// 加载指示与复制按钮，都是跨字段类型复用的通用件。
impl ElementKind {
    pub const FUSED_GROUP: Self = Self::new("kxed-fused-group");
    pub const TOGGLE_ON: Self = Self::new("kxed-toggle-on");
    pub const TOGGLE_OFF: Self = Self::new("kxed-toggle-off");
    pub const SPLIT: Self = Self::new("kxed-split");
    pub const LOADING_INDICATOR: Self = Self::new("kxed-loading-indicator");
    pub const COPY_BUTTON: Self = Self::new("kxed-copy-button");
}
