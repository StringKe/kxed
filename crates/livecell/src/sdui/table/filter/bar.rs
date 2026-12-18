//! 声明式顶部筛选栏 `FilterBar` 与层级包装器。

use super::advanced_search::AdvancedSearch;
use super::layout::{FilterTexts, FiltersLayout, DEFAULT_VISIBLE_FILTERS};
use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::query::TableCapabilities;
use crate::sdui::RenderSink;

/// 一站式筛选栏配置：组合基础/折叠筛选器、排布与可选业务高级搜索表单。
pub struct FilterBar {
    /// `None` 表示没显式选排布：表格取 `Bar`，宿主默认值可以改写。
    pub(crate) layout: Option<FiltersLayout>,
    pub(crate) filters: Vec<Box<dyn TableFilter>>,
    pub(crate) visible_count: usize,
    pub(crate) columns: Option<u8>,
    pub(crate) active_chips: bool,
    pub(crate) advanced_search: Option<AdvancedSearch>,
    pub(crate) texts: Option<FilterTexts>,
}

impl Default for FilterBar {
    fn default() -> Self {
        Self::new()
    }
}

impl FilterBar {
    pub fn new() -> Self {
        Self {
            layout: None,
            filters: Vec::new(),
            visible_count: DEFAULT_VISIBLE_FILTERS,
            columns: None,
            active_chips: true,
            advanced_search: None,
            texts: None,
        }
    }

    pub fn bar(self) -> Self {
        self.layout(FiltersLayout::Bar)
    }

    pub fn query(self) -> Self {
        self.layout(FiltersLayout::Query)
    }

    pub fn light(self) -> Self {
        self.layout(FiltersLayout::Light)
    }

    pub fn panel(self) -> Self {
        self.layout(FiltersLayout::Panel)
    }

    pub fn layout(mut self, layout: FiltersLayout) -> Self {
        self.layout = Some(layout);
        self
    }

    pub fn basic(mut self, filter: impl TableFilter) -> Self {
        self.filters.push(wrap_tier(filter, FilterTier::Basic));
        self
    }

    pub fn advanced(mut self, filter: impl TableFilter) -> Self {
        self.filters.push(wrap_tier(filter, FilterTier::Advanced));
        self
    }

    pub fn filter(mut self, filter: impl TableFilter) -> Self {
        self.filters.push(Box::new(filter));
        self
    }

    pub fn filters<F: TableFilter>(mut self, filters: impl IntoIterator<Item = F>) -> Self {
        self.filters.extend(
            filters
                .into_iter()
                .map(|filter| Box::new(filter) as Box<dyn TableFilter>),
        );
        self
    }

    pub fn with_visible_count(mut self, count: usize) -> Self {
        self.visible_count = count;
        self
    }

    pub fn with_columns(mut self, columns: u8) -> Self {
        self.columns = Some(columns);
        self
    }

    pub fn with_active_chips(mut self, active: bool) -> Self {
        self.active_chips = active;
        self
    }

    /// 挂接业务高级搜索表单（操作区渲染「高级搜索」入口，点击弹出居中宽表单弹窗）。
    pub fn advanced_search(mut self, search: AdvancedSearch) -> Self {
        self.advanced_search = Some(search);
        self
    }

    pub fn texts(mut self, texts: FilterTexts) -> Self {
        self.texts = Some(texts);
        self
    }

    pub fn capabilities(&self) -> TableCapabilities {
        let mut cap =
            TableCapabilities::new().filters(self.filters.iter().flat_map(|filter| filter.keys()));
        for filter in &self.filters {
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
}

struct TierOverride {
    inner: Box<dyn TableFilter>,
    tier: FilterTier,
}

pub(crate) fn wrap_tier(filter: impl TableFilter, tier: FilterTier) -> Box<dyn TableFilter> {
    Box::new(TierOverride {
        inner: Box::new(filter),
        tier,
    })
}

impl TableFilter for TierOverride {
    fn keys(&self) -> Vec<String> {
        self.inner.keys()
    }

    fn off_url_keys(&self) -> Vec<String> {
        self.inner.off_url_keys()
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        self.inner.label(ctx)
    }

    fn label_for_key(&self, key: &str, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.inner.label_for_key(key, ctx)
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn placeholder_hint(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.inner.placeholder_hint(ctx)
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        self.inner.control(filter, sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        self.inner.indicator(filter)
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        self.inner.summary(filter)
    }

    fn is_outer_label_hidden(&self) -> bool {
        self.inner.is_outer_label_hidden()
    }

    fn composite_group(&self) -> Option<(String, Vec<Vec<String>>)> {
        self.inner.composite_group()
    }

    fn active_chips(&self, filter: &PreparedFilter<'_>) -> Vec<(String, String, String)> {
        self.inner.active_chips(filter)
    }

    #[cfg(feature = "fly")]
    fn async_options_loader(&self) -> Option<(String, super::select::AsyncFilterOptionsLoader)> {
        self.inner.async_options_loader()
    }

    #[cfg(feature = "fly")]
    fn async_options_loaders(&self) -> Vec<(String, super::select::AsyncFilterOptionsLoader)> {
        self.inner.async_options_loaders()
    }
}
