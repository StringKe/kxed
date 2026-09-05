use super::{Closure, ClosureCtx, IntoClosure};

macro_rules! theme_closure {
    ($type:ty) => {
        impl<F> IntoClosure<$type> for F
        where
            F: Fn(&ClosureCtx<'_>) -> $type + Send + Sync + 'static,
        {
            fn into_closure(self) -> Closure<$type> {
                Closure::new(self)
            }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Primary,
    Gray,
    Success,
    Warning,
    Danger,
}

impl Color {
    pub const fn class(self) -> &'static str {
        match self {
            Self::Primary => "kxed-button-primary",
            Self::Gray => "kxed-button-gray",
            Self::Success => "kxed-button-success",
            Self::Warning => "kxed-button-warning",
            Self::Danger => "kxed-button-danger",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub const fn class(self) -> &'static str {
        match self {
            Self::Small => "kxed-button-sm",
            Self::Medium => "kxed-button-md",
            Self::Large => "kxed-button-lg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Filled,
    Outlined,
    Ghost,
}

impl Variant {
    pub const fn class(self) -> Option<&'static str> {
        match self {
            Self::Filled => None,
            Self::Outlined => Some("kxed-button-outlined"),
            Self::Ghost => Some("kxed-button-ghost"),
        }
    }
}

/// 主题槽位：渲染位点对应的一串默认 CSS class，不是字段类型，也不参与分派。
/// 内置槽位是下面的关联常量；第三方组件用 `new` 或 `input_control` 声明自己的槽位，
/// 主题只需为新 class 补样式，不必改动本类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElementKind {
    classes: &'static str,
    input_base: bool,
}

impl ElementKind {
    /// 声明一个不叠加基类的槽位，容器、装饰与非输入控件用它。
    pub const fn new(classes: &'static str) -> Self {
        Self {
            classes,
            input_base: false,
        }
    }

    /// 声明一个输入控件槽位：`Field::new` 会先写入 `ElementKind::INPUT` 的 class 再写入自己的，
    /// 因此自定义输入字段能拿到与内置 `TEXT_INPUT` 相同的 kxed-input 基础样式。
    pub const fn input_control(classes: &'static str) -> Self {
        Self {
            classes,
            input_base: true,
        }
    }

    /// 槽位自身的 class 串，不含 `ElementKind::INPUT` 基类。
    pub const fn default_classes(self) -> &'static str {
        self.classes
    }

    /// 是否为输入控件槽位，决定 `Field::new` 是否叠加 kxed-input 基类。
    pub const fn has_input_base(self) -> bool {
        self.input_base
    }
}

/// 框架内置槽位表：与仓库内 CSS 的 kxed-* class 一一对应。
impl ElementKind {
    pub const FIELD: Self = Self::new("kxed-field");
    pub const FIELD_HEADER: Self = Self::new("kxed-field-header");
    pub const LABEL: Self = Self::new("kxed-label");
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
    pub const WIZARD: Self = Self::new("kxed-wizard");
    pub const WIZARD_LIST: Self = Self::new("kxed-wizard-list");
    pub const WIZARD_PANEL: Self = Self::new("kxed-wizard-panel");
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
    pub const KEY_VALUE: Self = Self::new("kxed-key-value");
    pub const KEY_VALUE_ROW: Self = Self::new("kxed-key-value-row");
    pub const KEY_VALUE_ADD: Self = Self::new("kxed-key-value-add");
    pub const KEY_VALUE_DELETE: Self = Self::new("kxed-key-value-delete");
    pub const REPEATER: Self = Self::new("kxed-repeater");
    pub const REPEATER_ITEM: Self = Self::new("kxed-repeater-item");
    pub const REPEATER_HEADER: Self = Self::new("kxed-repeater-header");
    pub const REPEATER_ACTIONS: Self = Self::new("kxed-repeater-actions");
    pub const REPEATER_ADD: Self = Self::new("kxed-repeater-add");
    pub const BUILDER: Self = Self::new("kxed-builder");
    pub const BUILDER_BLOCK: Self = Self::new("kxed-builder-block");
    pub const BUILDER_HEADER: Self = Self::new("kxed-builder-header");
    pub const BUILDER_ACTIONS: Self = Self::new("kxed-builder-actions");
    pub const BUILDER_TYPES: Self = Self::new("kxed-builder-types");
    pub const TOGGLE_BUTTONS: Self = Self::new("kxed-toggle-buttons");
    pub const TOGGLE_BUTTON: Self = Self::new("kxed-toggle-button");
    pub const SECTION: Self = Self::new("kxed-section");
    pub const SECTION_HEADER: Self = Self::new("kxed-section-header");
    pub const SECTION_DESCRIPTION: Self = Self::new("kxed-section-description");
    pub const SECTION_BODY: Self = Self::new("kxed-section-body");
    pub const FIELDSET: Self = Self::new("kxed-fieldset");
    pub const FIELDSET_BODY: Self = Self::new("kxed-fieldset-body");
    pub const GRID: Self = Self::new("kxed-grid");
    pub const GROUP: Self = Self::new("kxed-group");
    pub const TABS: Self = Self::new("kxed-tabs");
    pub const TAB_LIST: Self = Self::new("kxed-tab-list");
    pub const TAB: Self = Self::new("kxed-tab");
    pub const TAB_PANEL: Self = Self::new("kxed-tab-panel");
    pub const BUTTON: Self = Self::new("kxed-button");
    pub const LINK: Self = Self::new("kxed-link");
    pub const PASSWORD_REVEAL: Self = Self::new("kxed-button kxed-button-ghost kxed-button-sm");
    pub const TABLE_WRAP: Self = Self::new("kxed-table-wrap");
    pub const TABLE: Self = Self::new("kxed-table");
    pub const TABLE_TOOLBAR: Self = Self::new("kxed-table-toolbar");
    pub const TABLE_SEARCH: Self = Self::new("kxed-table-search");
    pub const TABLE_HEAD: Self = Self::new("kxed-table-head");
    pub const TABLE_HEADER_CELL: Self = Self::new("kxed-table-header-cell");
    pub const TABLE_SORT: Self = Self::new("kxed-table-sort");
    pub const TABLE_BODY: Self = Self::new("kxed-table-body");
    pub const TABLE_ROW: Self = Self::new("kxed-table-row");
    pub const TABLE_CELL: Self = Self::new("kxed-table-cell");
    pub const TABLE_ROW_ACTIONS: Self = Self::new("kxed-table-row-actions");
    pub const TABLE_EMPTY: Self = Self::new("kxed-table-empty");
    pub const TABLE_ERROR: Self = Self::new("kxed-table-error");
    pub const TABLE_PAGINATION: Self = Self::new("kxed-table-pagination");
    pub const TABLE_PAGE_LINK: Self = Self::new("kxed-table-page-link");

    // Infolist 只读详情槽位：chrome 是 `<dl>` 语义，label 在值上方，不复用表单字段外壳。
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

    // Widget 仪表盘槽位：卡片 grid、统计数字与服务端算好坐标的 inline SVG 图表。
    pub const WIDGETS: Self = Self::new("kxed-widgets");
    pub const WIDGET: Self = Self::new("kxed-widget");
    pub const WIDGET_HEADER: Self = Self::new("kxed-widget-header");
    pub const WIDGET_HEADING: Self = Self::new("kxed-widget-heading");
    pub const WIDGET_DESCRIPTION: Self = Self::new("kxed-widget-description");
    pub const WIDGET_BODY: Self = Self::new("kxed-widget-body");
    pub const WIDGET_FOOTER: Self = Self::new("kxed-widget-footer");
    pub const STAT_GRID: Self = Self::new("kxed-stat-grid");
    pub const STAT: Self = Self::new("kxed-stat");
    pub const STAT_LABEL: Self = Self::new("kxed-stat-label");
    pub const STAT_VALUE: Self = Self::new("kxed-stat-value");
    pub const STAT_DESCRIPTION: Self = Self::new("kxed-stat-description");
    pub const STAT_ICON: Self = Self::new("kxed-stat-icon");
    pub const STAT_CHART: Self = Self::new("kxed-stat-chart");
    pub const CHART: Self = Self::new("kxed-chart");
    pub const CHART_SVG: Self = Self::new("kxed-chart-svg");
    pub const CHART_LEGEND: Self = Self::new("kxed-chart-legend");
    pub const CHART_LEGEND_ITEM: Self = Self::new("kxed-chart-legend-item");
    pub const CHART_AXIS: Self = Self::new("kxed-chart-axis");
    pub const CHART_SERIES: Self = Self::new("kxed-chart-series");
}

theme_closure!(Color);
theme_closure!(Size);
theme_closure!(Variant);
