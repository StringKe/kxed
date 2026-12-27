//! 脱离表格使用的查询表单、顶部筛选栏与浮层筛选，例如放在 List 或仪表盘上方。
//! `FilterState` 只持有筛选、草稿与展开状态，不取数；它与数据组件同名时共用同一组 `<名>_f_<键>` URL 键，提交后导航到新地址，数据组件在 mount 里从同一个地址解出同一组筛选。

use super::advanced_search::AdvancedSearch;
use super::bar::{FilterBar, wrap_tier};
use super::layout::{DEFAULT_VISIBLE_FILTERS, FilterArea, render_bar, render_light, render_query};
use super::{FilterTexts, FilterTier, TableFilter};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::table::query::{TableCapabilities, TableQuery};
use crate::sdui::table::records::RecordPage;
use crate::sdui::table::state::{TableEvent, TableState};
use crate::sdui::{ComponentEvent, EventCtx, RenderSink, RenderSsr};

/// 独立筛选区的状态。它复用表格状态的 URL 编码、事件解析与草稿规则，只是没有数据源。
#[derive(Clone)]
pub struct FilterState {
    table: TableState,
}

impl FilterState {
    /// `name` 必须与被筛选的数据组件同名，两边才会读写同一组 URL 键。
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            table: TableState::preloaded(name, RecordPage::default()),
        }
    }

    /// 筛选的初始值，同时决定 URL 与 wire 上筛选值回解成什么 JSON 形状。
    pub fn with_defaults(mut self, defaults: TableQuery) -> Self {
        self.table = self.table.with_defaults(defaults);
        self
    }

    /// 浏览器能驱动哪些筛选键，通常取自 `QueryFilter::capabilities`、`BarFilter::capabilities` 或 `LightFilter::capabilities`。
    pub fn declare(mut self, capabilities: TableCapabilities) -> Self {
        self.table = self.table.declare(capabilities);
        self
    }

    pub fn read_location(&mut self, path: &str, query: Option<&str>) {
        self.table.read_location(path, query);
    }

    pub const fn query(&self) -> &TableQuery {
        self.table.query()
    }

    /// 底层状态，取控件 target、草稿路径与清除链接用。
    pub const fn state(&self) -> &TableState {
        &self.table
    }

    pub fn apply_event(&mut self, event: &ComponentEvent) -> TableEvent {
        self.table.apply_event(event)
    }

    /// 组件 `event` 的入口：应用事件并把清掉的草稿写回 store。返回 `Reload` 时调用 `sync_url`。
    pub fn handle(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) -> TableEvent {
        let outcome = self.table.apply_event(event);
        for (path, value) in self.table.take_writes() {
            ctx.write_field(path, value);
        }
        outcome
    }

    pub fn matches_location(&self) -> bool {
        self.table.matches_location()
    }

    /// 导航到带着当前筛选的地址，其他组件的 URL 键原样保留。
    pub fn sync_url(&self, ctx: &mut EventCtx<'_>) {
        self.table.sync_url(ctx);
    }

    pub fn url(&self) -> String {
        self.table.url_for(self.table.query())
    }
}

/// 独立筛选组件共用的构造项。
struct FilterSet {
    state: FilterState,
    filters: Vec<Box<dyn TableFilter>>,
    advanced_search: Option<AdvancedSearch>,
    texts: FilterTexts,
    active_chips: bool,
    columns: Option<u8>,
}

impl FilterSet {
    fn new(state: &FilterState) -> Self {
        Self {
            state: state.clone(),
            filters: Vec::new(),
            advanced_search: None,
            texts: FilterTexts::default(),
            active_chips: true,
            columns: None,
        }
    }

    fn capabilities(&self) -> TableCapabilities {
        let mut cap =
            TableCapabilities::new().filters(self.filters.iter().flat_map(|filter| filter.keys()));
        for filter in &self.filters {
            cap = cap.multi_filters(filter.multi_keys());
            let off_url = filter.off_url_keys();
            if !off_url.is_empty() {
                cap = cap.off_url_filters(off_url);
            }
            if let Some((group_id, option_keys)) = filter.composite_group() {
                cap = cap.composite_group(group_id, option_keys);
            }
        }
        match &self.advanced_search {
            Some(search) => cap.merge(search.capabilities()),
            None => cap,
        }
    }

    fn area<'a>(&'a self, ctx: &ClosureCtx<'a>, visible: usize) -> FilterArea<'a> {
        FilterArea {
            state: &self.state.table,
            ctx: *ctx,
            filters: &self.filters,
            advanced_search: self.advanced_search.as_ref(),
            texts: &self.texts,
            visible,
            columns: self.columns,
            active_chips: self.active_chips,
            search: None,
            trigger: true,
            refresh: None,
        }
    }
}

macro_rules! filter_set_builders {
    ($component:ident) => {
        impl $component {
            pub fn filter(mut self, filter: impl TableFilter) -> Self {
                self.set.filters.push(Box::new(filter));
                self
            }

            pub fn filters<F: TableFilter>(mut self, filters: impl IntoIterator<Item = F>) -> Self {
                self.set.filters.extend(
                    filters
                        .into_iter()
                        .map(|filter| Box::new(filter) as Box<dyn TableFilter>),
                );
                self
            }

            /// 整组替换界面文案。
            pub fn texts(mut self, texts: FilterTexts) -> Self {
                self.set.texts = texts;
                self
            }

            /// 已登记筛选器占用的键，交给 `FilterState::declare` 与数据组件的状态。
            pub fn capabilities(&self) -> TableCapabilities {
                self.set.capabilities()
            }

            pub fn render_to_string(&self) -> String {
                crate::RenderSsrExt::render_to_string(self)
            }
        }

        impl RenderSsr for $component {
            fn render_to(&self, sink: &mut RenderSink<'_>) {
                self.render_schema(&ClosureCtx::empty(), sink);
            }
        }
    };
}

/// 独立的栅格查询表单。
pub struct QueryFilter {
    set: FilterSet,
    visible: usize,
}

impl QueryFilter {
    pub fn make(state: &FilterState) -> Self {
        Self {
            set: FilterSet::new(state),
            visible: DEFAULT_VISIBLE_FILTERS,
        }
    }

    /// 折叠时显示前几个筛选项，其余收进「展开」；与 `Table::visible_filter_count` 同名同义。
    pub fn visible_filter_count(mut self, count: usize) -> Self {
        self.visible = count;
        self
    }

    /// 挂接业务高级搜索弹窗表单。
    pub fn advanced_search(mut self, search: AdvancedSearch) -> Self {
        self.set.advanced_search = Some(search);
        self
    }

    pub fn with_active_chips(mut self, active: bool) -> Self {
        self.set.active_chips = active;
        self
    }
}

filter_set_builders!(QueryFilter);

impl SchemaComponent for QueryFilter {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let _ = render_query(&self.set.area(ctx, self.visible), sink);
    }
}

/// 独立的顶部单行筛选栏。
pub struct BarFilter {
    set: FilterSet,
}

impl BarFilter {
    pub fn make(state: &FilterState) -> Self {
        Self {
            set: FilterSet::new(state),
        }
    }

    pub fn from_bar(state: &FilterState, bar: FilterBar) -> Self {
        let mut set = FilterSet::new(state);
        set.filters = bar.filters;
        set.advanced_search = bar.advanced_search;
        set.active_chips = bar.active_chips;
        set.columns = bar.columns;
        if let Some(texts) = bar.texts {
            set.texts = texts;
        }
        Self { set }
    }

    pub fn basic(mut self, filter: impl TableFilter) -> Self {
        self.set.filters.push(wrap_tier(filter, FilterTier::Basic));
        self
    }

    pub fn advanced(mut self, filter: impl TableFilter) -> Self {
        self.set
            .filters
            .push(wrap_tier(filter, FilterTier::Advanced));
        self
    }

    pub fn advanced_search(mut self, search: AdvancedSearch) -> Self {
        self.set.advanced_search = Some(search);
        self
    }

    pub fn with_columns(mut self, columns: u8) -> Self {
        self.set.columns = Some(columns);
        self
    }

    pub fn with_active_chips(mut self, active: bool) -> Self {
        self.set.active_chips = active;
        self
    }
}

filter_set_builders!(BarFilter);

impl SchemaComponent for BarFilter {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let _ = render_bar(&self.set.area(ctx, usize::MAX), sink);
    }
}

/// 独立的一行浮层筛选。
pub struct LightFilter {
    set: FilterSet,
}

impl LightFilter {
    pub fn make(state: &FilterState) -> Self {
        Self {
            set: FilterSet::new(state),
        }
    }

    pub fn advanced_search(mut self, search: AdvancedSearch) -> Self {
        self.set.advanced_search = Some(search);
        self
    }
}

filter_set_builders!(LightFilter);

impl SchemaComponent for LightFilter {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let _ = render_light(&self.set.area(ctx, usize::MAX), sink);
    }
}
