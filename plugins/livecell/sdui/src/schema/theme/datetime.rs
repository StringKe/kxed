//! 日期时间域槽位：月历模式的容器、触发器、面板、表头与日格。
//! 原生 input 模式不新增槽位，它复用 `ElementKind::TEXT_INPUT` 与字段外壳。

use super::kind::ElementKind;

/// 月历槽位。`DATE_PICKER` 是定位参照物，面板绝对定位挂在它下方，
/// 因此月历模式不走 `kxed-input-wrap`：那一层的 overflow: hidden 会把面板裁掉。
impl ElementKind {
    pub const DATE_PICKER: Self = Self::new("kxed-date-picker");
    pub const DATE_TRIGGER: Self = Self::new("kxed-date-trigger");
    pub const CALENDAR: Self = Self::new("kxed-calendar");
    pub const CALENDAR_HEADER: Self = Self::new("kxed-calendar-header");
    pub const CALENDAR_NAV: Self = Self::new("kxed-calendar-nav");
    pub const CALENDAR_TITLE: Self = Self::new("kxed-calendar-title");
    pub const CALENDAR_GRID: Self = Self::new("kxed-calendar-grid");
    pub const CALENDAR_WEEKDAY: Self = Self::new("kxed-calendar-weekday");
    pub const CALENDAR_CELL: Self = Self::new("kxed-calendar-cell");
    pub const CALENDAR_DAY: Self = Self::new("kxed-calendar-day");
}
