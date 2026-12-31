//! 工具栏构造项：全局搜索、筛选区与其排布、列显隐、每页条数与分组下拉。

use super::Table;
use crate::sdui::Size;
#[cfg(feature = "fly")]
use crate::sdui::schema::IntoSchema;
use crate::sdui::schema::{Closure, IntoClosure, IntoSchemaSlot, SchemaSlot, SchemaSource};
use crate::sdui::table::filter::{
    AdvancedSearch, DEFAULT_VISIBLE_FILTERS, FilterBar, FilterTexts, FilterTier, FiltersLayout,
    TableFilter, wrap_tier,
};
use crate::sdui::table::query::MAX_PER_PAGE;
use crate::sdui::table::tab::{FilterTabs, TableTab};
use std::sync::LazyLock;
use std::time::Duration;

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

pub(crate) struct TableToolbar {
    pub searchable: bool,
    pub search_label: Closure<String>,
    pub search_placeholder: Closure<String>,
    pub search_debounce: Duration,
    pub column_search_debounce: Duration,
    /// 工具条内置控件的尺寸档；密度只管行高，两者不联动。
    pub size: Size,
    pub extra: Option<SchemaSlot>,
    pub actions: Option<SchemaSource>,
    pub below: Option<SchemaSlot>,
    /// Fly 列表页的排法，值为筛选是否排在部件之上；独立使用的表格为 `None`。
    pub page_filters_above: Option<bool>,
    pub filters: Vec<Box<dyn TableFilter>>,
    pub filters_layout: FiltersLayout,
    pub filters_layout_explicit: bool,
    pub visible_filter_count: usize,
    pub bar_columns: Option<u8>,
    pub active_chips: bool,
    pub advanced_search: Option<AdvancedSearch>,
    pub filter_texts: FilterTexts,
    pub columns_label: Closure<String>,
    pub per_page_options: Vec<u32>,
    pub per_page_label: Closure<String>,
    pub groups: Vec<(String, Closure<String>)>,
    pub group_label: Closure<String>,
    pub group_none_label: Closure<String>,
    pub refreshable: bool,
    pub refresh_label: Closure<String>,
    pub tabs: FilterTabs,
}

impl TableToolbar {
    pub(super) fn new() -> Self {
        static SEARCH: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-search"));
        static KEYWORD: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-keyword"));
        static COLUMNS: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-columns"));
        static PER_PAGE: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-per-page"));
        static GROUP_BY: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-group-by"));
        static NO_GROUPING: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-table-no-grouping"));
        static REFRESH: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-refresh"));
        Self {
            searchable: false,
            search_label: KEYWORD.clone(),
            search_placeholder: SEARCH.clone(),
            search_debounce: SEARCH_DEBOUNCE,
            column_search_debounce: SEARCH_DEBOUNCE,
            size: Size::Sm,
            extra: None,
            actions: None,
            below: None,
            page_filters_above: None,
            filters: Vec::new(),
            filters_layout: FiltersLayout::Bar,
            filters_layout_explicit: false,
            visible_filter_count: DEFAULT_VISIBLE_FILTERS,
            bar_columns: None,
            active_chips: true,
            advanced_search: None,
            filter_texts: FilterTexts::default(),
            columns_label: COLUMNS.clone(),
            per_page_options: Vec::new(),
            per_page_label: PER_PAGE.clone(),
            groups: Vec::new(),
            group_label: GROUP_BY.clone(),
            group_none_label: NO_GROUPING.clone(),
            refreshable: false,
            refresh_label: REFRESH.clone(),
            tabs: FilterTabs::new(),
        }
    }
}

impl Table {
    /// 在工具条里放一个搜索框，输入静默后回传到 `field:$table.<表>.search`。要让搜索词同样进入 URL，在事件被本表接下之后调用 `TableState::sync_url`。
    pub fn searchable(mut self) -> Self {
        self.toolbar.searchable = true;
        self
    }

    pub fn search_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.search_label = label.into_closure();
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.toolbar.search_placeholder = placeholder.into_closure();
        self
    }

    pub fn search_debounce(mut self, delay: Duration) -> Self {
        self.toolbar.search_debounce = delay;
        self
    }

    /// 单列搜索框的静默期，默认与全局搜索一致。
    pub fn column_search_debounce(mut self, delay: Duration) -> Self {
        self.toolbar.column_search_debounce = delay;
        self
    }

    /// 工具条里搜索框、筛选与列设置 summary、LightFilter 触发器和下拉的尺寸档，缺省 `Md`。
    /// 放进 `toolbar(..)` 的自定义按钮按同一档写 `size`。
    pub fn toolbar_size(mut self, size: Size) -> Self {
        self.toolbar.size = size;
        self
    }

    /// 工具条里的自定义控件或动作槽位。控件名用 `TableState::filter_path` 取，一条更新因此既写进 store 又落到查询的同一维筛选上。
    pub fn toolbar<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.toolbar.extra = Some(content.into_schema_slot());
        self
    }

    /// 表格上方自定义内容槽（排在工具栏之前），接收文本、组件、Action 或其组合。
    pub fn header<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.header = Some(content.into_schema_slot());
        self
    }

    /// 表格下方自定义内容槽（排在分页之后），接收文本、组件、Action 或其组合。
    pub fn footer<M>(mut self, content: impl IntoSchemaSlot<M>) -> Self {
        self.footer = Some(content.into_schema_slot());
        self
    }

    /// Fly 列表页放进工具条的页面动作，排在 `toolbar(..)` 的自定义控件之后，两者互不覆盖。
    #[cfg(feature = "fly")]
    pub(crate) fn toolbar_actions(mut self, schema: impl IntoSchema) -> Self {
        self.toolbar.actions = Some(schema.into_schema());
        self
    }

    /// Fly 列表页：页签排在容器外；筛选默认进标题带第二行，`filters_above` 时排在部件之上。
    #[cfg(feature = "fly")]
    pub(crate) fn page_layout(mut self, filters_above: bool) -> Self {
        self.toolbar.page_filters_above = Some(filters_above);
        self
    }

    /// Fly 列表页放在页签之后、批量操作条与表格之前的内容。
    #[cfg(feature = "fly")]
    pub(crate) fn below_filters(mut self, content: impl IntoSchemaSlot) -> Self {
        self.toolbar.below = Some(content.into_schema_slot());
        self
    }

    /// 追加一个筛选器。面板与「已生效筛选」指示条都按登记顺序渲染。
    pub fn filter(mut self, filter: impl TableFilter) -> Self {
        self.toolbar.filters.push(Box::new(filter));
        self
    }

    /// 追加一个归入高级抽屉或折叠区的筛选器。
    pub fn advanced_filter(mut self, filter: impl TableFilter) -> Self {
        self.toolbar
            .filters
            .push(wrap_tier(filter, FilterTier::Advanced));
        self
    }

    pub fn filters<F>(mut self, filters: impl IntoIterator<Item = F>) -> Self
    where
        F: TableFilter,
    {
        self.toolbar.filters.extend(
            filters
                .into_iter()
                .map(|filter| Box::new(filter) as Box<dyn TableFilter>),
        );
        self
    }

    /// 整组注入声明式筛选栏配置（布局、基础/高级筛选器、条件构建器与胶囊开关）。
    pub fn filter_bar(mut self, bar: FilterBar) -> Self {
        self.toolbar.filters.extend(bar.filters);
        // 没写排布的筛选栏不算显式声明，宿主（如 Fly 的 `PanelDefaults`）仍可经 `filters_layout_or` 改写。
        if let Some(layout) = bar.layout {
            self.toolbar.filters_layout = layout;
            self.toolbar.filters_layout_explicit = true;
        }
        self.toolbar.visible_filter_count = bar.visible_count;
        if let Some(columns) = bar.columns {
            self.toolbar.bar_columns = Some(columns);
        }
        self.toolbar.active_chips = bar.active_chips;
        if let Some(search) = bar.advanced_search {
            self.toolbar.advanced_search = Some(search);
        }
        if let Some(texts) = bar.texts {
            self.toolbar.filter_texts = texts;
        }
        self
    }

    /// 挂接业务高级搜索弹窗表单（按业务分组、页签与固定控件声明，提交后统一写入 `TableQuery::filters`）。
    pub fn advanced_search(mut self, search: AdvancedSearch) -> Self {
        self.toolbar.advanced_search = Some(search);
        self
    }

    pub fn filters_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.filter_texts.label = label.into_closure();
        self
    }

    pub fn clear_filters_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.filter_texts.clear_all = label.into_closure();
        self
    }

    /// 筛选区排布，缺省是顶部筛选栏（`Bar`）。多种排布共用同一组筛选器、URL 键与 wire 路径。
    pub fn filters_layout(mut self, layout: FiltersLayout) -> Self {
        self.toolbar.filters_layout = layout;
        self.toolbar.filters_layout_explicit = true;
        self
    }

    /// 应用未显式指定筛选排布时回落到宿主默认值；已显式声明 `filters_layout` 或 `filter_bar` 时保持不变。
    pub fn filters_layout_or(mut self, layout: FiltersLayout) -> Self {
        if !self.toolbar.filters_layout_explicit {
            self.toolbar.filters_layout = layout;
        }
        self
    }

    pub fn with_active_chips(mut self, active: bool) -> Self {
        self.toolbar.active_chips = active;
        self
    }

    /// 查询表单折叠时显示前几个筛选项，其余收进「展开」。只对 `FiltersLayout::Query` 生效。
    pub fn visible_filter_count(mut self, count: usize) -> Self {
        self.toolbar.visible_filter_count = count;
        self
    }

    /// 整组替换筛选区文案，包括 `filters_label` 与 `clear_filters_label` 设置的两项。
    pub fn filter_texts(mut self, texts: FilterTexts) -> Self {
        self.toolbar.filter_texts = texts;
        self
    }

    /// 列显隐面板的标题。面板列出全部数据列，`always_visible` 的列不给勾选框。
    pub fn columns_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.columns_label = label.into_closure();
        self
    }

    /// 每页条数可选项。取值一律被夹在 1..=MAX_PER_PAGE，超出的选项被丢弃。
    pub fn per_page_options(mut self, options: impl IntoIterator<Item = u32>) -> Self {
        self.toolbar.per_page_options = options
            .into_iter()
            .filter(|option| *option >= 1 && *option <= MAX_PER_PAGE)
            .collect();
        self
    }

    /// 应用没有声明每页条数可选项时用这一组，已声明的保持不变。宿主给全部列表统一的缺省用它，不覆盖单表的选择。
    pub fn per_page_options_or(self, options: impl IntoIterator<Item = u32>) -> Self {
        if self.toolbar.per_page_options.is_empty() {
            self.per_page_options(options)
        } else {
            self
        }
    }

    pub fn per_page_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.per_page_label = label.into_closure();
        self
    }

    /// 可选的分组列。选中之后 `RecordSource` 会收到分组维度，并负责返回按组排好序的记录。
    pub fn group(mut self, column: impl Into<String>, label: impl IntoClosure<String>) -> Self {
        self.toolbar
            .groups
            .push((column.into(), label.into_closure()));
        self
    }

    pub fn group_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.group_label = label.into_closure();
        self
    }

    pub fn group_none_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.group_none_label = label.into_closure();
        self
    }

    /// 在工具条右侧选项区放一个一键刷新按钮，点击发 `$table.<表>.$reload`。
    pub fn refreshable(mut self) -> Self {
        self.toolbar.refreshable = true;
        self
    }

    pub fn refresh_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toolbar.refresh_label = label.into_closure();
        self
    }

    /// 表格顶部筛选标签组，支持角标计数、URL `?tab=` 同步与可选列集/附加筛选。表格没有标题也没有筛选时占标题带的标题位置，否则排在白面板最上面。
    pub fn filter_tabs(mut self, tabs: FilterTabs) -> Self {
        self.toolbar.tabs = tabs;
        self
    }

    /// 向顶部筛选标签组追加一个标签。
    pub fn tab(mut self, tab: TableTab) -> Self {
        self.toolbar.tabs = self.toolbar.tabs.tab(tab);
        self
    }
}
