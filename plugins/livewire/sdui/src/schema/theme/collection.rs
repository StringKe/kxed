//! 集合字段与滑块的补充槽位：折叠 chrome、table 模式的表格骨架、block 预览与刻度。
//! 与 `layout` 里的基础集合槽位分开，因为这些形态是可选的，主题可以只给基础形态出样式。

use super::kind::ElementKind;

/// Repeater 的可选形态。table 模式自带一套表格骨架 class，不复用 `kxed-table`：
/// 表格组件的 class 带排序与筛选 chrome 的样式假设，套到子表单上会撑坏行高。
impl ElementKind {
    pub const REPEATER_BODY: Self = Self::new("kxed-repeater-body");
    pub const REPEATER_TOGGLE: Self = Self::new("kxed-repeater-toggle");
    pub const REPEATER_LABEL: Self = Self::new("kxed-repeater-label");
    pub const REPEATER_TABLE: Self = Self::new("kxed-repeater-table");
    pub const REPEATER_TABLE_HEAD: Self = Self::new("kxed-repeater-table-head");
    pub const REPEATER_TABLE_CELL: Self = Self::new("kxed-repeater-table-cell");
    pub const REPEATER_ROW: Self = Self::new("kxed-repeater-row");
    pub const REPEATER_SIMPLE: Self = Self::new("kxed-repeater-simple");
    pub const REPEATER_SIMPLE_ITEM: Self = Self::new("kxed-repeater-simple-item");
}

/// Builder 的可选形态：折叠体、block 图标与只读预览。
/// 预览与表单互斥，两者共用 `kxed-builder-block` 外壳，只换内部内容。
impl ElementKind {
    pub const BUILDER_BODY: Self = Self::new("kxed-builder-body");
    pub const BUILDER_TOGGLE: Self = Self::new("kxed-builder-toggle");
    pub const BUILDER_ICON: Self = Self::new("kxed-builder-icon");
    pub const BUILDER_LABEL: Self = Self::new("kxed-builder-label");
    pub const BUILDER_PREVIEW: Self = Self::new("kxed-builder-preview");
}

/// KeyValue 的表头与重排按钮。键列只读时表头仍要标出两列语义，否则读屏只听得到两个空输入框。
impl ElementKind {
    pub const KEY_VALUE_HEAD: Self = Self::new("kxed-key-value-head");
    pub const KEY_VALUE_HEADING: Self = Self::new("kxed-key-value-heading");
    pub const KEY_VALUE_REORDER: Self = Self::new("kxed-key-value-reorder");
}

/// 单控件的可选形态：滑块填充轨道与刻度由 CSS 变量驱动，
/// textarea 自适应高度靠 `field-sizing: content`，两者都不需要 JS。
impl ElementKind {
    pub const SLIDER_FILLED: Self = Self::new("kxed-slider-filled");
    pub const SLIDER_PIPS: Self = Self::new("kxed-slider-pips");
    pub const SLIDER_PIP: Self = Self::new("kxed-slider-pip");
    pub const TEXTAREA_AUTOSIZE: Self = Self::new("kxed-textarea-autosize");
}
