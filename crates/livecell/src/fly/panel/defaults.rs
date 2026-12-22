//! Panel 全局默认值配置：`Panel::defaults(PanelDefaults::new()...)` 集中声明表格密度、分页模式、默认排序、文本自动 trim 与日期/时区偏好，并通过上下文下发给子页面。

use crate::fly::resource::{AfterCreate, AfterUpdate, RecordTrail};
use crate::sdui::display::EMPTY_TEXT;
use crate::sdui::table::{
    FiltersLayout, SortDirection, TableCapabilities, TableDensity, TableQuery, TableSort,
    DEFAULT_PER_PAGE,
};
use serde_json::Value;
use std::cell::RefCell;
use std::future::Future;

tokio::task_local! {
    static TASK_DEFAULTS: PanelDefaults;
}

thread_local! {
    static SYNC_DEFAULTS: RefCell<Option<PanelDefaults>> = const { RefCell::new(None) };
}

/// 全站默认表格密度；`Compact` 对应紧凑行高（`TableDensity::Small`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PanelTableDensity {
    Compact,
    #[default]
    Comfortable,
    Spacious,
}

impl PanelTableDensity {
    pub const fn to_table_density(self) -> TableDensity {
        match self {
            Self::Compact => TableDensity::Small,
            Self::Comfortable => TableDensity::Middle,
            Self::Spacious => TableDensity::Large,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Comfortable => "comfortable",
            Self::Spacious => "spacious",
        }
    }
}

impl From<TableDensity> for PanelTableDensity {
    fn from(density: TableDensity) -> Self {
        match density {
            TableDensity::Small => Self::Compact,
            TableDensity::Middle => Self::Comfortable,
            TableDensity::Large => Self::Spacious,
        }
    }
}

/// 全站默认表格分页模式：`Cursor` 适合 TiDB 等大表场景避免深分页偏移。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PaginationMode {
    #[default]
    Page,
    Cursor,
}

impl PaginationMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Cursor => "cursor",
        }
    }
}

/// Panel 级全局默认值：在 `Panel::defaults(...)` 中声明，自动下发给子页面上下文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelDefaults {
    table_density: PanelTableDensity,
    pagination_mode: PaginationMode,
    filters_layout: FiltersLayout,
    per_page: u16,
    default_sort: Option<TableSort>,
    trim_text_inputs: bool,
    after_create: AfterCreate,
    after_update: AfterUpdate,
    empty_text: &'static str,
    record_trail: Option<RecordTrail>,
    date_format: String,
    datetime_format: String,
    timezone: String,
}

impl Default for PanelDefaults {
    fn default() -> Self {
        Self::new()
    }
}

impl PanelDefaults {
    pub fn new() -> Self {
        Self {
            table_density: PanelTableDensity::Comfortable,
            pagination_mode: PaginationMode::Page,
            filters_layout: FiltersLayout::Panel,
            per_page: 25,
            default_sort: Some(TableSort::descending("created_at")),
            trim_text_inputs: false,
            after_create: AfterCreate::Index,
            after_update: AfterUpdate::Stay,
            empty_text: EMPTY_TEXT,
            record_trail: None,
            date_format: "YYYY-MM-DD".to_owned(),
            datetime_format: "YYYY-MM-DD HH:mm".to_owned(),
            timezone: "UTC".to_owned(),
        }
    }

    /// 读取当前 Panel 上下文中的全局默认值；脱离 Panel 运行时返回缺省实例。
    pub fn current() -> Self {
        if let Some(defaults) = SYNC_DEFAULTS.with(|slot| slot.borrow().clone()) {
            return defaults;
        }
        TASK_DEFAULTS
            .try_with(Clone::clone)
            .unwrap_or_else(|_| Self::new())
    }

    pub fn table_density(mut self, density: PanelTableDensity) -> Self {
        self.table_density = density;
        self
    }

    pub fn compact_tables(self) -> Self {
        self.table_density(PanelTableDensity::Compact)
    }

    pub fn pagination_mode(mut self, mode: PaginationMode) -> Self {
        self.pagination_mode = mode;
        self
    }

    pub fn cursor_pagination(self) -> Self {
        self.pagination_mode(PaginationMode::Cursor)
    }

    pub fn filters_layout(mut self, layout: FiltersLayout) -> Self {
        self.filters_layout = layout;
        self
    }

    pub fn per_page(mut self, per_page: u16) -> Self {
        self.per_page = per_page.max(1);
        self
    }

    /// 配置全站默认排序字段与方向（默认按 `created_at` 倒序，适配 TiDB 避开主键排序）；空白列名会关闭默认排序。
    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let column = column.into();
        let trimmed = column.trim();
        self.default_sort = (!trimmed.is_empty()).then(|| TableSort::new(trimmed, direction));
        self
    }

    pub fn default_sort_asc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Ascending)
    }

    pub fn default_sort_desc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Descending)
    }

    /// 显式关闭全站默认排序。
    pub fn without_default_sort(mut self) -> Self {
        self.default_sort = None;
        self
    }

    pub fn trim_text_inputs(mut self) -> Self {
        self.trim_text_inputs = true;
        self
    }

    /// 新建与编辑保存成功后都进记录详情，员工当场看到存下的值；`CreatePage::after_create` 与 `EditPage::after_update` 显式指定时优先。
    pub fn open_view_after_save(mut self) -> Self {
        self.after_create = AfterCreate::View;
        self.after_update = AfterUpdate::View;
        self
    }

    /// 表格、详情与数值格式化里空值显示的文字，默认「—」；空白文字不生效。列与条目自己的 `.placeholder(..)` 优先。
    pub fn empty_text(mut self, text: &'static str) -> Self {
        if !text.trim().is_empty() {
            self.empty_text = text;
        }
        self
    }

    /// 有 `updated_at` 的记录在详情页末尾显示「创建与更新」：时间、操作人，删除过的再加删除信息。取记录原值，不要求资源声明这些字段；资源详情已经写出的不重复。
    pub fn record_trail(mut self, trail: RecordTrail) -> Self {
        self.record_trail = Some(trail);
        self
    }

    pub fn date_format(mut self, format: impl Into<String>) -> Self {
        set_non_empty(&mut self.date_format, format);
        self
    }

    pub fn datetime_format(mut self, format: impl Into<String>) -> Self {
        set_non_empty(&mut self.datetime_format, format);
        self
    }

    pub fn timezone(mut self, iana: impl Into<String>) -> Self {
        set_non_empty(&mut self.timezone, iana);
        self
    }

    /// 每个空单元格都会读一次，只取这一项，不克隆整份默认值。
    pub(crate) fn scoped_empty_text() -> &'static str {
        SYNC_DEFAULTS
            .with(|slot| slot.borrow().as_ref().map(|defaults| defaults.empty_text))
            .or_else(|| TASK_DEFAULTS.try_with(|defaults| defaults.empty_text).ok())
            .unwrap_or(EMPTY_TEXT)
    }

    pub(crate) const fn current_record_trail(&self) -> Option<&RecordTrail> {
        self.record_trail.as_ref()
    }

    pub(crate) const fn current_after_create(&self) -> AfterCreate {
        self.after_create
    }

    pub(crate) const fn current_after_update(&self) -> AfterUpdate {
        self.after_update
    }

    pub const fn current_table_density(&self) -> PanelTableDensity {
        self.table_density
    }

    pub const fn current_pagination_mode(&self) -> PaginationMode {
        self.pagination_mode
    }

    pub const fn current_filters_layout(&self) -> FiltersLayout {
        self.filters_layout
    }

    pub const fn current_per_page(&self) -> u16 {
        self.per_page
    }

    pub fn current_default_sort(&self) -> Option<&TableSort> {
        self.default_sort.as_ref()
    }

    pub const fn should_trim_text_inputs(&self) -> bool {
        self.trim_text_inputs
    }

    /// 读取当前生效的全站日期格式模板；脱离 Panel 上下文时安全回退默认值 `"YYYY-MM-DD"`。
    pub fn current_date_format(&self) -> &str {
        &self.date_format
    }

    /// 读取当前生效的全站日期时间格式模板；脱离 Panel 上下文时安全回退默认值 `"YYYY-MM-DD HH:mm"`。
    pub fn current_datetime_format(&self) -> &str {
        &self.datetime_format
    }

    pub fn current_timezone(&self) -> &str {
        &self.timezone
    }

    fn apply_non_sort(&self, mut query: TableQuery) -> TableQuery {
        let per_page = u32::from(self.per_page);
        if query.per_page() == DEFAULT_PER_PAGE && per_page != DEFAULT_PER_PAGE {
            query = query.with_per_page(per_page);
        }
        if self.pagination_mode == PaginationMode::Cursor && !query.uses_cursor() {
            query = query.cursor_pagination();
        }
        if query.density().is_none() && self.table_density != PanelTableDensity::Comfortable {
            query = query.with_density(self.table_density.to_table_density());
        }
        query
    }

    /// 将全局默认值合并到未显式覆盖的 `TableQuery` 字段上：不覆盖已显式设置的 `per_page`、排序与密度，也不覆盖显式禁用默认排序的查询。
    pub fn apply_to_table_query(&self, query: TableQuery) -> TableQuery {
        let mut query = self.apply_non_sort(query);
        if query.sorts().is_empty() && !query.is_default_sort_disabled() {
            if let Some(sort) = &self.default_sort {
                query = query.with_sort(sort.clone());
            }
        }
        query
    }

    /// 按表格能力白名单合并全局默认值：仅在目标列声明了 `sortable()` 且查询未显式覆写或禁用排序时注入 `default_sort`，避免无该列的资源触发后端拒绝。
    pub fn apply_to_table_query_for_capabilities(
        &self,
        query: TableQuery,
        capabilities: &TableCapabilities,
    ) -> TableQuery {
        let mut query = self.apply_non_sort(query);
        if query.sorts().is_empty() && !query.is_default_sort_disabled() {
            if let Some(sort) = &self.default_sort {
                if capabilities.allows_sort(sort.column()) {
                    query = query.with_sort(sort.clone());
                }
            }
        }
        query
    }

    /// 按 `trim_text_inputs` 开关规范化单个字符串输入。
    pub fn normalize_text<'a>(&self, input: &'a str) -> &'a str {
        if self.trim_text_inputs {
            input.trim()
        } else {
            input
        }
    }

    /// 按 `trim_text_inputs` 开关递归规范化表单 JSON 载荷中的字符串值。
    pub fn normalize_json_text(&self, value: &mut Value) {
        if !self.trim_text_inputs {
            return;
        }
        match value {
            Value::String(text) => {
                let trimmed = text.trim();
                if trimmed.len() != text.len() {
                    *text = trimmed.to_owned();
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.normalize_json_text(item);
                }
            }
            // 富文本文档里的空格是正文：裁掉会粘连词语，只含空格的文字节点还会变成不合规的空串。
            Value::Object(map)
                if map.get("type").and_then(Value::as_str) == Some("doc")
                    && map.get("content").is_some_and(Value::is_array) => {}
            Value::Object(map) => {
                for item in map.values_mut() {
                    self.normalize_json_text(item);
                }
            }
            _ => {}
        }
    }
}

pub(crate) async fn scope_async<F, R>(defaults: PanelDefaults, future: F) -> R
where
    F: Future<Output = R>,
{
    TASK_DEFAULTS.scope(defaults, future).await
}

pub(crate) fn scope_sync<R>(defaults: &PanelDefaults, f: impl FnOnce() -> R) -> R {
    SYNC_DEFAULTS.with(|slot| {
        let prev = slot.borrow_mut().replace(defaults.clone());
        struct Guard(Option<PanelDefaults>);
        impl Drop for Guard {
            fn drop(&mut self) {
                SYNC_DEFAULTS.with(|slot| *slot.borrow_mut() = self.0.take());
            }
        }
        let _guard = Guard(prev);
        f()
    })
}

impl super::Panel {
    /// 集中配置全站默认表格密度、分页模式、默认排序、文本自动 trim 与日期/时区显示偏好。
    pub fn defaults(mut self, defaults: PanelDefaults) -> Self {
        self.shared.defaults = defaults;
        self
    }

    pub fn current_defaults(&self) -> &PanelDefaults {
        &self.shared.defaults
    }
}

fn set_non_empty(slot: &mut String, raw: impl Into<String>) {
    let trimmed = raw.into().trim().to_owned();
    if !trimmed.is_empty() {
        *slot = trimmed;
    }
}
